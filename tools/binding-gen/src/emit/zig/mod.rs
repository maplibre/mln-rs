//! The Zig emitter: from the model alone, the Zig binding's generated
//! source, `maplibre_native.zig`, and its public API dump, `api.txt`.
//!
//! The binding calls the C API directly: `@import("c")` is the headers
//! that translate-c reads, and `@import("support")` is bindings/zig's
//! handwritten runtime of errors, diagnostics, delivery queues, completions
//! and callbacks' user data. Every C name comes from the model's C
//! projection, and every C form from the shared C ABI (`super::c_abi`), so
//! that the binding calls each function as the headers declare it. A
//! function or type that has no C form yet is left out, and `api.txt` lists
//! it with the reason.
//!
//! | Model | Zig |
//! |---|---|
//! | enum | `enum(u32)` of the C constants, open to values it doesn't name |
//! | flags | `packed struct(u32)` or `(u64)` of a bool per bit, and its named sets |
//! | record, options | `struct`, with `toC` and, where decoded, `fromC` |
//! | optional | `?T`, a field `?T = null`, which sets its bit |
//! | error kind | `Error` |
//! | union | `union(Kind)` over the C kinds, `void` for a variant without a payload |
//! | newtype | `enum(T) { _ }` |
//! | object | `struct { handle }`, with `deinit` or `release` and `dispose` |
//! | callback | a context, a function per call and a `deinit` |
//! | registration | `struct` of the callback, its queue and its settings, and an options field `?T = null` that the function that takes the options gives C |
//! | wake | an options field `?Wake = null`, which the function that takes the options gives C |
//! | text, JSON, bytes | `[]const u8` |
//! | list | `[]const T` |
//! | list of a fixed capacity | `support.Fixed(T, capacity)` |
//! | returned text | `[]u8` that the caller frees |
//! | returned list | `support.Strided(T)`, or the caller's `[]T` as long as a parameter |
//! | callback's list | `support.Strided(T)` of records, or `[]const T` of a `T` whose Zig form is its C one |
//! | completion | a `Completion(T)` parameter, `T` its value or `void`; a command's `?Completion(T)` |
//! | started object | the object, with a `Completion(void)` of its readiness |
//!
//! A method's result that holds text, bytes or lists borrows them from the
//! library until the next call of the method on the same object, from any
//! thread, or until the object is released, and a completion's value until
//! `complete` returns.
//! | constant | `pub const` |

mod docs;
mod names;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c;
use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    Api, Constant, Doc, ErrorDoc, ErrorKind, Execution, Field, FlagBit, Function, IdWidth, Param, Pass, Phases, Prim,
    REGISTRATION_CALLBACK, Repr, Role, TypeDef, TypeKind, TypeRef, Variant,
};

use self::docs::Extra;
use super::c_abi::{self, CType, ModuleFunction, Place};
use super::text::{join_and, reflow, words};
use crate::Output;

/// The committed public API dump, relative to the repository.
pub const API_DUMP: &str = "bindings/zig/api.txt";

/// The generated source, relative to the directory it's emitted to.
pub const SOURCE: &str = "maplibre_native.zig";

/// The generated errors, relative to the directory they're emitted to: the
/// module `errors`, which `support` imports and re-exports.
pub const ERRORS: &str = "errors.zig";

/// The names that the generated source declares at its top level, besides
/// the model's types, constants and modules.
const TOP_LEVEL: &[&str] = &[
    "std",
    "Allocator",
    "c",
    "support",
    "Error",
    "Diagnostic",
    "DeliveryQueue",
    "Wake",
    "Completion",
    "WebObject",
    "checkVersion",
];

/// The parameters and locals that generated functions declare beside the
/// model's parameters.
const LOCALS: &[&str] = &[
    "self",
    "allocator",
    "arena",
    "arena_state",
    "completion",
    "diagnostic",
    "out",
    "raw",
    "value",
    "item",
    "ptr",
    "function",
    "user_data",
    "context",
    "payload",
];

/// The handwritten runtime, relative to the repository, whose public
/// declarations the API dump lists first.
pub const SUPPORT: &str = "bindings/zig/src/support.zig";

/// The generated source, `maplibre_native.zig`, and its public API dump,
/// `api.txt`, which lists `support`'s public declarations, the text of
/// [`SUPPORT`], first.
///
/// # Errors
///
/// When the model holds a name that Zig can't declare where it must, such
/// as a parameter named like a module.
pub fn emit(api: &Api, support: &str) -> Result<Vec<Output>, String> {
    let (source, dump) = render(api, support)?;
    Ok(vec![
        Output { path: PathBuf::from(SOURCE), contents: source },
        Output { path: PathBuf::from(ERRORS), contents: errors() },
        Output { path: PathBuf::from("api.txt"), contents: dump },
    ])
}

/// The committed public API dump, bindings/zig/api.txt.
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
    let mut emitter = Emitter::new(&model);
    emitter.plan()?;
    let (source, generated) = emitter.file()?;
    let mut dump = String::from(DUMP_HEADER);
    dump.push_str("\n// The handwritten runtime, src/support.zig.\n\n");
    for line in support_api(support) {
        dump.push_str(&line);
        dump.push('\n');
    }
    dump.push_str("\n// The errors, errors.zig, which the runtime re-exports.\n\n");
    for line in support_api(&errors()) {
        dump.push_str(&line);
        dump.push('\n');
    }
    dump.push_str("\n// The generated source.\n\n");
    dump.push_str(&generated);
    Ok((source, dump))
}

/// `errors.zig`: `Error`, an error for each failing status of the C API
/// (`c::Status`), and `errorOf` and `statusOf` between the two. It depends
/// on no surface, so `support` imports it too.
fn errors() -> String {
    let mut out = String::from(ERRORS_HEADER);
    let failing = || c::Status::ALL.into_iter().filter(|status| *status != c::Status::Ok);
    out.push_str("\n/// The errors of a call or of a completion, one for each failing\n/// `mln_status`.\npub const Error = error{\n");
    for status in failing() {
        let mut doc = status.summary().to_owned();
        if status == c::Status::Error(ErrorKind::Failed) {
            doc.push_str(" A status that this binding doesn't know is this error too.");
        }
        for paragraph in reflow(&doc, 80 - "    /// ".len()) {
            for line in paragraph {
                let _ = writeln!(out, "    /// {line}");
            }
        }
        let _ = writeln!(out, "    {},", status.name());
    }
    out.push_str("};\n\n/// The error of a failing status, or null for `MLN_STATUS_OK`.\npub fn errorOf(status: c.mln_status) ?Error {\n    return switch (status) {\n        c.MLN_STATUS_OK => null,\n");
    for status in failing() {
        let _ = writeln!(out, "        c.{} => error.{},", status.constant(), status.name());
    }
    out.push_str("        else => error.Failed,\n    };\n}\n\n/// The status of an error, or `MLN_STATUS_OK` for null.\npub fn statusOf(err: ?Error) c.mln_status {\n    const value = err orelse return c.MLN_STATUS_OK;\n    return switch (value) {\n");
    for status in failing() {
        let _ = writeln!(out, "        error.{} => c.{},", status.name(), status.constant());
    }
    out.push_str("    };\n}\n");
    out
}

/// The public declarations of a Zig file as `zig fmt` writes it, without
/// their bodies or docs: each public constant, each public function's
/// signature, and each public container's fields and public declarations.
/// A public function that returns a type shows the struct that it returns.
fn support_api(source: &str) -> Vec<String> {
    let lines: Vec<&str> = source.lines().collect();
    let mut out = Vec::new();
    let mut at = 0;
    support_members(&lines, &mut at, "", true, &mut out);
    out
}

/// The members of the container whose body starts at `lines[*at]`, at
/// `pad`, up to its closing line, which it consumes unless `top`.
fn support_members(lines: &[&str], at: &mut usize, pad: &str, top: bool, out: &mut Vec<String>) {
    while *at < lines.len() {
        let trimmed = lines[*at].trim();
        if !top && trimmed.starts_with('}') {
            *at += 1;
            return;
        }
        if trimmed.is_empty() || trimmed.starts_with("//") {
            *at += 1;
            continue;
        }
        let declaration =
            ["pub ", "const ", "var ", "fn ", "comptime ", "test "].iter().any(|keyword| trimmed.starts_with(keyword))
                || trimmed == "comptime {";
        if !declaration {
            // A field, or a member of an error set or enum.
            if !top {
                out.push(format!("{pad}{trimmed}"));
            }
            *at += 1;
            continue;
        }
        // The declaration's head: its lines up to one that opens a body or
        // ends it.
        let mut head = String::new();
        let mut depth = 0;
        while *at < lines.len() {
            let line = lines[*at].trim();
            *at += 1;
            depth += braces(line);
            if !head.is_empty() && !head.ends_with('(') && !line.starts_with(')') {
                head.push(' ');
            }
            head.push_str(line);
            if line.ends_with(['{', '}', ';']) {
                break;
            }
        }
        let head = head.replace(",)", ")");
        let public = head.starts_with("pub ");
        if depth <= 0 {
            if public {
                out.push(format!("{pad}{head}"));
            }
            continue;
        }
        if !public {
            skip_body(lines, at, depth);
        } else if head.starts_with("pub fn ") && head.ends_with(") type {") {
            out.push(format!("{pad}{head}"));
            let inner = format!("{pad}        ");
            let mut depth = depth;
            while *at < lines.len() && depth > 0 {
                let line = lines[*at].trim();
                if line == "return struct {" {
                    out.push(format!("{pad}    return struct {{"));
                    *at += 1;
                    support_members(lines, at, &inner, false, out);
                    out.push(format!("{pad}    }};"));
                    continue;
                }
                depth += braces(line);
                *at += 1;
            }
            out.push(format!("{pad}}}"));
        } else if head.starts_with("pub fn ") {
            out.push(format!("{pad}{};", head.trim_end_matches('{').trim_end()));
            skip_body(lines, at, depth);
        } else {
            out.push(format!("{pad}{head}"));
            support_members(lines, at, &format!("{pad}    "), false, out);
            out.push(format!("{pad}}};"));
        }
    }
}

/// Skips the rest of a body that `depth` braces open.
fn skip_body(lines: &[&str], at: &mut usize, mut depth: i32) {
    while *at < lines.len() && depth > 0 {
        depth += braces(lines[*at]);
        *at += 1;
    }
}

/// How many more braces `line` opens than it closes, outside strings,
/// characters and comments.
fn braces(line: &str) -> i32 {
    let mut count = 0;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '{' => count += 1,
            '}' => count -= 1,
            '"' | '\'' => {
                while let Some(inner) = chars.next() {
                    if inner == '\\' {
                        chars.next();
                    } else if inner == c {
                        break;
                    }
                }
            }
            '/' if chars.clone().next() == Some('/') => break,
            _ => {}
        }
    }
    count
}

/// A declaration of the generated source, and its lines in the API dump.
#[derive(Default)]
struct Item {
    source: String,
    dump: Vec<String>,
}

struct Emitter<'m, 'a> {
    model: &'m Model<'a>,
    /// The types that the binding leaves out, with why.
    skipped_types: BTreeMap<String, String>,
    /// The functions that the binding leaves out, by id, with why.
    skipped_functions: BTreeMap<String, String>,
    /// The records and unions that the binding decodes from C, because
    /// functions return them or callbacks receive them.
    decoded: BTreeSet<String>,
}

impl<'m, 'a> Emitter<'m, 'a> {
    fn new(model: &'m Model<'a>) -> Self {
        Self { model, skipped_types: BTreeMap::new(), skipped_functions: BTreeMap::new(), decoded: BTreeSet::new() }
    }

    fn api(&self) -> &'a Api {
        self.model.api
    }

    /// Finds what the binding decodes and what it leaves out: a type whose
    /// form fails, or that names a type left out, and a function whose C
    /// form fails or whose Zig form does.
    fn plan(&mut self) -> Result<(), String> {
        self.check_names()?;
        for function in &self.api().functions {
            if let Some(result) = &function.result {
                self.decode(result);
            }
        }
        for def in &self.api().types {
            if let TypeKind::Callback { params, .. } = &def.kind {
                for param in params {
                    self.decode(&param.ty);
                }
            }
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
        for function in &self.api().functions {
            if let Err(error) = self.function(function, 0) {
                self.skipped_functions.insert(function.id.clone(), error);
            }
        }
        Ok(())
    }

    /// Notes the records and unions that a value of `ty` decodes.
    fn decode(&mut self, ty: &TypeRef) {
        match ty {
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Completion(Some(inner)) => self.decode(inner),
            TypeRef::Ref(id) => {
                let Ok(def) = self.model.ty(id) else { return };
                if !self.decoded.insert(id.clone()) {
                    return;
                }
                match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        for field in fields {
                            self.decode(&field.ty);
                        }
                    }
                    TypeKind::Union { variants, .. } => {
                        for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                            self.decode(payload);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Fails when a module, a function's parameter or a callback's takes a
    /// name that the generated source declares itself.
    fn check_names(&self) -> Result<(), String> {
        let modules: BTreeSet<&str> = self.api().modules.iter().map(|module| module.name.as_str()).collect();
        for module in &modules {
            if TOP_LEVEL.contains(module) {
                return Err(format!("the Zig binding declares `{module}` itself, so no module can take its name"));
            }
        }
        let check = |owner: &str, name: &str| {
            // A parameter's C form is a local `raw_<name>`.
            if TOP_LEVEL.contains(&name) || LOCALS.contains(&name) || modules.contains(name) || name.starts_with("raw_")
            {
                Err(format!("`{owner}`: the Zig binding declares `{name}` itself, so no parameter can take its name"))
            } else {
                Ok(())
            }
        };
        for function in &self.api().functions {
            // An object's struct holds its handle as `handle`.
            if function.owner.is_some() && function.name == "handle" {
                return Err(format!(
                    "`{}`: an object's Zig struct holds its `handle`, so no method can take its name",
                    function.id
                ));
            }
            for param in &function.params {
                check(&function.id, &param.name)?;
            }
        }
        for def in &self.api().types {
            if let TypeKind::Callback { params, .. } = &def.kind {
                for param in params {
                    check(&def.id, &param.name)?;
                }
            }
        }
        Ok(())
    }

    /// The whole source and the generated part of the API dump.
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
        for module in &self.api().modules {
            for constant in self.api().constants.iter().filter(|constant| constant.module == module.name) {
                push(self.constant(constant));
            }
            for def in self.api().types.iter().filter(|def| def.module == module.name) {
                // C calls a stream's callback with its items' fields.
                if !self.skipped_types.contains_key(&def.id) && !c_abi::flattened_only(self.model, def) {
                    push(self.ty(def)?);
                }
            }
            let functions: Vec<&Function> = self
                .api()
                .functions
                .iter()
                .filter(|function| function.module == module.name && function.owner.is_none())
                .filter(|function| !self.skipped_functions.contains_key(&function.id))
                .collect();
            if !functions.is_empty() {
                push(self.namespace(&module.name, &module.doc, &functions)?);
            }
        }
        let skipped: Vec<(&String, &String)> = self.skipped_types.iter().chain(self.skipped_functions.iter()).collect();
        if !skipped.is_empty() {
            dump.push_str("\n// Left out: the model's items that this binding has no form for yet, and why.\n");
            for (id, reason) in skipped {
                let _ = writeln!(dump, "// {id}: {reason}");
            }
        }
        Ok((source, dump))
    }

    fn constant(&self, constant: &Constant) -> Item {
        let mut source =
            docs::comment(self.model, &constant.doc, &Extra { c: Some(&constant.c), ..Extra::default() }, 0);
        let name = names::ident(&constant.id);
        let ty = prim(constant.ty);
        let _ = writeln!(source, "pub const {name}: {ty} = c.{};", constant.c);
        Item { source, dump: vec![format!("pub const {name}: {ty} = {};", constant.value)] }
    }

    fn ty(&self, def: &TypeDef) -> Result<Item, String> {
        match &def.kind {
            TypeKind::Enum { values, .. } => Ok(self.enumeration(def, values)),
            TypeKind::Flags { of, offset, repr, bits, constants } => {
                self.flags(def, of.as_deref(), *offset, *repr, bits, constants)
            }
            TypeKind::Record { sized, fields } => self.record(def, *sized, fields, false),
            TypeKind::Options { sized, fields } => self.record(def, *sized, fields, true),
            TypeKind::Union { variants, .. } => self.union(def, variants),
            TypeKind::Newtype { inner } => self.newtype(def, inner),
            TypeKind::Callback { method, method_doc, params, returns, synchronous, .. } => {
                self.callback(def, (method, method_doc), params, returns.as_ref(), *synchronous)
            }
            TypeKind::Registration { callback, optional_callback, fields, .. } => {
                self.registration(def, callback, *optional_callback, fields)
            }
            TypeKind::Object { phases } => self.object(def, *phases),
        }
    }

    fn doc(&self, doc: &Doc, c: &str, indent: usize) -> String {
        docs::comment(self.model, doc, &Extra { c: Some(c), ..Extra::default() }, indent)
    }

    fn enumeration(&self, def: &TypeDef, values: &[mln_ffi_model::schema::EnumValue]) -> Item {
        let name = names::ty(&def.id);
        let mut source = docs::comment(
            self.model,
            &def.doc,
            &Extra {
                notes: vec!["A newer library can return values that this binding doesn't name.".to_owned()],
                c: Some(&def.c.name),
                ..Extra::default()
            },
            0,
        );
        let mut dump = vec![format!("pub const {name} = enum(u32) {{")];
        let _ = writeln!(source, "pub const {name} = enum(u32) {{");
        for value in values {
            source.push_str(&docs::comment(self.model, &value.doc, &Extra::default(), 4));
            let ident = names::ident(&value.name);
            let _ = writeln!(source, "    {ident} = c.{},", value.c);
            dump.push(format!("    {ident} = {},", value.value));
        }
        source.push_str("    _,\n};\n");
        dump.push("    _,".to_owned());
        dump.push("};".to_owned());
        Item { source, dump }
    }

    fn flags(
        &self,
        def: &TypeDef,
        of: Option<&str>,
        offset: u32,
        repr: Repr,
        own: &[FlagBit],
        constants: &[mln_ffi_model::schema::FlagConstant],
    ) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let width = repr.bits();
        let bits = def.c.bits.as_ref().ok_or_else(|| format!("`{}` has no C bits", def.id))?;
        // Each bit's name and doc, by bit.
        let mut by_bit: BTreeMap<u32, (&str, &Doc, &str)> = BTreeMap::new();
        let names_of: Vec<&str> = if let Some(of) = of {
            let TypeKind::Enum { values, .. } = &self.model.ty(of)?.kind else {
                return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
            };
            for value in values {
                let Some(bit) = value.value.checked_sub(offset) else { continue };
                if bit >= width {
                    return Err(format!("`{}.{}` takes bit {bit}, past a u{width}'s", def.id, value.name));
                }
                let c = bits.get(&value.name).ok_or_else(|| format!("`{}.{}` has no C bit", def.id, value.name))?;
                by_bit.insert(bit, (&value.name, &value.doc, c));
            }
            values.iter().map(|value| value.name.as_str()).collect()
        } else {
            for bit in own {
                let c = bits.get(&bit.name).ok_or_else(|| format!("`{}.{}` has no C bit", def.id, bit.name))?;
                by_bit.insert(bit.bit, (&bit.name, &bit.doc, c));
            }
            own.iter().map(|bit| bit.name.as_str()).collect()
        };
        let mut source = self.doc(&def.doc, &def.c.name, 0);
        let mut dump = vec![format!("pub const {name} = packed struct(u{width}) {{")];
        let _ = writeln!(source, "pub const {name} = packed struct(u{width}) {{");
        let mut next = 0;
        let pad = |source: &mut String, from: u32, to: u32| {
            if to > from {
                let _ = writeln!(source, "    _{from}: u{} = 0,", to - from);
            }
        };
        for (bit, (value, doc, _)) in &by_bit {
            pad(&mut source, next, *bit);
            source.push_str(&docs::comment(self.model, doc, &Extra::default(), 4));
            let ident = names::ident(value);
            let _ = writeln!(source, "    {ident}: bool = false,");
            dump.push(format!("    {ident}: bool = false, // bit {bit}"));
            next = bit + 1;
        }
        pad(&mut source, next, width);
        let mut checks = Vec::new();
        for (value, _, c) in by_bit.values() {
            checks.push(format!("{name}{{ .{} = true }}", names::ident(value)));
            checks.push((*c).to_owned());
        }
        for constant in constants {
            if names_of.contains(&constant.name.as_str()) {
                return Err(format!("`{}.{}` names both a bit and a set", def.id, constant.name));
            }
            source.push('\n');
            source.push_str(&docs::comment(self.model, &constant.doc, &Extra::default(), 4));
            let ident = names::ident(&constant.name);
            let set: Vec<String> =
                constant.values.iter().map(|value| format!(".{} = true", names::ident(value))).collect();
            let set = if set.is_empty() { ".{}".to_owned() } else { format!(".{{ {} }}", set.join(", ")) };
            let _ = writeln!(source, "    pub const {ident}: {name} = {set};");
            dump.push(format!("    pub const {ident}: {name} = {set};"));
            checks.push(format!("{name}.{ident}"));
            checks.push(constant.c.clone());
        }
        source.push_str("\n    comptime {\n        // Each bit and set is the C API's.\n");
        for pair in checks.chunks(2) {
            let _ =
                writeln!(source, "        std.debug.assert(@as(u{width}, @bitCast({})) == c.{});", pair[0], pair[1]);
        }
        source.push_str("    }\n};\n");
        dump.push("};".to_owned());
        Ok(Item { source, dump })
    }

    fn newtype(&self, def: &TypeDef, inner: &TypeRef) -> Result<Item, String> {
        let name = names::ty(&def.id);
        // An integer that names a platform object is an enum of it too, whose
        // 0 an optional one holds as null.
        let ty = match inner {
            TypeRef::Prim(inner) if inner.range().is_some() => prim(*inner),
            TypeRef::NativeId(IdWidth::U32) | TypeRef::WebObject => "u32",
            TypeRef::NativeId(IdWidth::U64) => "u64",
            _ => return Err(format!("`{}`: the Zig emitter has no form for a newtype of {inner:?}", def.id)),
        };
        let mut source = self.doc(&def.doc, &def.c.name, 0);
        let _ = writeln!(source, "pub const {name} = enum({ty}) {{\n    _,\n}};");
        Ok(Item { source, dump: vec![format!("pub const {name} = enum({ty}) {{ _ }};")] })
    }

    /// A record, or with `options` an options type, whose fields set their
    /// bits in its mask.
    fn record(&self, def: &TypeDef, sized: bool, fields: &[Field], options: bool) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let c_type = format!("c.{}", def.c.name);
        // The C form, which fails for what C has no form for yet.
        c_abi::record_members(self.model, def)?;
        let mut source = self.doc(&def.doc, &def.c.name, 0);
        let mut dump = vec![format!("pub const {name} = struct {{")];
        let _ = writeln!(source, "pub const {name} = struct {{");
        for field in fields {
            source.push_str(&docs::comment(self.model, &field.doc, &Extra::default(), 4));
            let ident = names::ident(&field.name);
            let (ty, default) = match (self.fixed_type(field)?, &field.ty) {
                (Some(ty), _) => (ty, if options { " = .{}" } else { "" }),
                // A wake is off when null.
                (None, TypeRef::Wake) => ("?Wake".to_owned(), " = null"),
                (None, TypeRef::List(item)) if self.strided(def, field)? => {
                    (format!("support.Strided({})", self.zig_type(item)?), if options { " = .{}" } else { "" })
                }
                (None, ty) => (self.zig_type(ty)?, self.default(ty, options)?),
            };
            let _ = writeln!(source, "    {ident}: {ty}{default},");
            dump.push(format!("    {ident}: {ty}{default},"));
        }
        // A record that the library lends lists of views into its memory,
        // which a caller has no form of.
        let lends_views = self.lends_views(&def.id)?;
        let arena = fields.iter().any(|field| self.field_needs_arena(field));
        let mut body = String::new();
        if sized {
            let _ = writeln!(body, "        raw.size = @sizeOf({c_type});");
        }
        for field in fields.iter().filter(|_| !lends_views) {
            self.field_to_c(def, field, &mut body)?;
        }
        let (params, returns, doc) = if arena {
            (
                format!("self: {name}, arena: Allocator"),
                format!("Allocator.Error!{c_type}"),
                "The C value of `self`, whose lists are in memory of `arena`'s.",
            )
        } else {
            (format!("self: {name}"), c_type.clone(), "The C value of `self`.")
        };
        if !lends_views {
            source.push('\n');
            let _ = writeln!(source, "    /// {doc}");
            let _ = writeln!(source, "    pub fn toC({params}) {returns} {{");
            if body.is_empty() {
                let _ = writeln!(source, "        _ = self;\n        return std.mem.zeroes({c_type});");
            } else {
                let _ = writeln!(source, "        var raw = std.mem.zeroes({c_type});");
                source.push_str(&body);
                source.push_str("        return raw;\n");
            }
            source.push_str("    }\n");
            dump.push(format!("    pub fn toC({params}) {returns};"));
        }
        if self.decoded.contains(&def.id) {
            let returns = if self.decode_fails(&TypeRef::Ref(def.id.clone()))? {
                format!("error{{Failed}}!{name}")
            } else {
                name.clone()
            };
            source.push_str("\n    /// The value of `raw`, whose text, lists and handles stay the library's.\n");
            if self.decode_fails(&TypeRef::Ref(def.id.clone()))? {
                source.push_str("    /// A union of a kind that this binding doesn't know is `error.Failed`.\n");
            }
            let _ = writeln!(source, "    pub fn fromC(raw: {c_type}) {returns} {{");
            if fields.is_empty() {
                source.push_str("        _ = raw;\n        return .{};\n");
            } else {
                source.push_str("        return .{\n");
                for field in fields {
                    let value = self.field_from_c(def, field)?;
                    let _ = writeln!(source, "            .{} = {value},", names::ident(&field.name));
                }
                source.push_str("        };\n");
            }
            source.push_str("    }\n");
            dump.push(format!("    pub fn fromC(raw: {c_type}) {returns};"));
        }
        source.push_str("};\n");
        dump.push("};".to_owned());
        Ok(Item { source, dump })
    }

    /// A field's default: none for an optional, empty for an options'
    /// list, bytes or text, and the defaults of options in options. Any
    /// other options field is required, as the model's are, so it has none.
    fn default(&self, ty: &TypeRef, options: bool) -> Result<&'static str, String> {
        Ok(match ty {
            TypeRef::Optional(_) => " = null",
            TypeRef::List(_) | TypeRef::Bytes if options => " = &.{}",
            TypeRef::String | TypeRef::Json if options => " = \"\"",
            TypeRef::Ref(id) if options && matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                if !self.has_defaults(id)? {
                    return Err(format!(
                        "the Zig emitter has no default for options `{id}`, which have a required field"
                    ));
                }
                " = .{}"
            }
            _ => "",
        })
    }

    /// Whether every field of options `id` has a default, so that `.{}`
    /// makes them.
    fn has_defaults(&self, id: &str) -> Result<bool, String> {
        let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind else { return Ok(false) };
        for field in fields {
            if self.fixed_type(field)?.is_some() || matches!(field.ty, TypeRef::Wake) {
                continue;
            }
            if self.default(&field.ty, true)?.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The statements of `toC` that set `field`'s members of `raw` from
    /// `self`.
    fn field_to_c(&self, def: &TypeDef, field: &Field, out: &mut String) -> Result<(), String> {
        let ident = names::ident(&field.name);
        let value = format!("self.{ident}");
        let member = &ident;
        if let Some(bit) = field.bit.get() {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{}.{}` has a bit but isn't optional", def.id, field.name));
            };
            let c_bit = field
                .c
                .as_ref()
                .and_then(|c| c.bit.as_deref())
                .ok_or_else(|| format!("`{}.{}` has bit {bit} but no C name for it", def.id, field.name))?;
            if let TypeRef::List(_) = &**inner {
                let count = field.c.as_ref().and_then(|c| c.count.as_deref());
                let count = count.ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))?;
                let (pointer, length, statements) = self.list_to_c(inner, "value", &format!("c_{}", field.name))?;
                let statements: String = statements.lines().fold(String::new(), |mut out, line| {
                    let _ = writeln!(out, "    {line}");
                    out
                });
                let _ = writeln!(
                    out,
                    "        if ({value}) |value| {{\n{statements}            raw.fields |= c.{c_bit};\n            \
                     raw.{member} = {pointer};\n            raw.{count} = {length};\n        }}"
                );
                return Ok(());
            }
            let converted = self.to_c(inner, "value")?;
            let _ = writeln!(
                out,
                "        if ({value}) |value| {{\n            raw.fields |= c.{c_bit};\n            raw.{member} = \
                 {converted};\n        }}"
            );
            return Ok(());
        }
        let count = field.c.as_ref().and_then(|c| c.count.as_deref());
        match &field.ty {
            // The function that takes the options gives the library the
            // wake or registration, which `toC` can't release when the call
            // fails.
            TypeRef::Wake => {}
            TypeRef::Optional(inner) if self.is_registration(inner) => {}
            TypeRef::List(item) if field.capacity.is_some() => {
                let count = count.ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))?;
                let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                let to_c = if self.same_layout(item)? { "toC" } else { "toCEach" };
                let _ = writeln!(
                    out,
                    "        raw.{member} = {value}.{to_c}({c_item});\n        raw.{count} = {value}.len;"
                );
            }
            TypeRef::List(_) | TypeRef::Bytes => {
                let count = count.ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))?;
                let (pointer, length, statements) = self.list_to_c(&field.ty, &value, &format!("c_{}", field.name))?;
                out.push_str(&statements);
                let _ = writeln!(out, "        raw.{member} = {pointer};\n        raw.{count} = {length};");
                if let (Some(stride), TypeRef::List(item)) =
                    (field.c.as_ref().and_then(|c| c.stride.as_deref()), &field.ty)
                {
                    let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                    let _ = writeln!(out, "        raw.{stride} = @sizeOf({c_item});");
                }
            }
            TypeRef::Optional(inner) => {
                let converted = match &**inner {
                    TypeRef::String | TypeRef::Json => format!("support.optionalView({value})"),
                    TypeRef::ErrorKind => format!("support.statusOf({value})"),
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                        format!("if ({value}) |value| value.handle else 0")
                    }
                    inner @ (TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject) => {
                        optional_platform_object_to_c(inner, &value)
                    }
                    // A newtype of a platform object is an enum of its integer.
                    TypeRef::Ref(id) if self.model.ty(id)?.kind.is_platform_newtype() => {
                        format!("if ({value}) |value| @backingInt(value) else 0")
                    }
                    other => {
                        return Err(format!(
                            "`{}.{}`: the Zig emitter has no form for an optional {other:?} without a bit",
                            def.id, field.name
                        ));
                    }
                };
                let _ = writeln!(out, "        raw.{member} = {converted};");
            }
            ty => {
                let converted = self.to_c(ty, &value)?;
                let _ = writeln!(out, "        raw.{member} = {converted};");
            }
        }
        Ok(())
    }

    /// A list's or bytes' C pointer and length, and the statements that
    /// convert its items into `local` first when their Zig form isn't their
    /// C one.
    fn list_to_c(&self, ty: &TypeRef, value: &str, local: &str) -> Result<(String, String, String), String> {
        match ty {
            TypeRef::Bytes => Ok((format!("{value}.ptr"), format!("{value}.len"), String::new())),
            TypeRef::List(item) if self.same_layout(item)? => {
                Ok((format!("@ptrCast({value}.ptr)"), format!("{value}.len"), String::new()))
            }
            TypeRef::List(item) => {
                let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                let converted = self.to_c(item, "item")?;
                let statements = format!(
                    "        const {local} = try arena.alloc({c_item}, {value}.len);\n        for ({value}, {local}) \
                     |item, *out| out.* = {converted};\n"
                );
                Ok((format!("{local}.ptr"), format!("{local}.len"), statements))
            }
            other => Err(format!("{other:?} is no list")),
        }
    }

    /// The C value of `value`, a Zig value of `ty` that is one C member.
    fn to_c(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativePointer | TypeRef::NativeId(_) => value.to_owned(),
            TypeRef::String | TypeRef::Json => format!("support.view({value})"),
            TypeRef::WebObject => format!("@backingInt({value})"),
            TypeRef::ErrorKind => format!("support.statusOf({value})"),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Newtype { .. } => format!("@backingInt({value})"),
                    TypeKind::Flags { .. } => format!("@bitCast({value})"),
                    TypeKind::Object { .. } => format!("{value}.handle"),
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        if self.lends_views(id)? {
                            return Err(format!(
                                "the Zig emitter passes no `{id}`, which it decodes with views of the library's lists"
                            ));
                        }
                        if self.needs_arena(ty) { format!("try {value}.toC(arena)") } else { format!("{value}.toC()") }
                    }
                    TypeKind::Callback { .. } | TypeKind::Registration { .. } => {
                        return Err(format!("the Zig emitter converts no `{id}` in place"));
                    }
                }
            }
            other => return Err(format!("the Zig emitter has no single C member for {other:?}")),
        })
    }

    /// The Zig value of `field` of a C record or options `def`, `raw`.
    fn field_from_c(&self, def: &TypeDef, field: &Field) -> Result<String, String> {
        let member = format!("raw.{}", names::ident(&field.name));
        if let (Some(_), TypeRef::Optional(inner)) = (field.bit.get(), &field.ty) {
            let c_bit = field
                .c
                .as_ref()
                .and_then(|c| c.bit.as_deref())
                .ok_or_else(|| format!("`{}` has a bit but no C name for it", field.name))?;
            let value = self.decoded_value(inner, &member)?;
            return Ok(format!("if (raw.fields & c.{c_bit} != 0) {value} else null"));
        }
        let count = || {
            field.c.as_ref().and_then(|c| c.count.as_deref()).ok_or_else(|| format!("`{}` has no C count", field.name))
        };
        match &field.ty {
            TypeRef::List(item) if field.capacity.is_some() => Ok(if self.same_layout(item)? {
                format!(".fromC(&{member}, raw.{})", count()?)
            } else if self.decode_fails(item)? {
                format!("try .tryFromCEach(&{member}, raw.{})", count()?)
            } else {
                format!(".fromCEach(&{member}, raw.{})", count()?)
            }),
            TypeRef::Bytes => Ok(format!("support.items(u8, {member}, raw.{})", count()?)),
            TypeRef::List(item) if self.same_layout(item)? => {
                Ok(format!("support.items({}, {member}, raw.{})", self.zig_type(item)?, count()?))
            }
            // A view of the items, at the stride that the library gives a
            // list of sized records, and at their C size otherwise.
            TypeRef::List(item) if self.strided(def, field)? => {
                let stride = match field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    Some(stride) => format!("raw.{stride}"),
                    None => format!("@sizeOf({})", ctype(&c_abi::value(self.model, item, Place::Field)?)),
                };
                Ok(format!(".{{ .items = {member}, .item_size = {stride}, .len = raw.{} }}", count()?))
            }
            TypeRef::List(item) => Err(format!("the Zig emitter decodes no list of {item:?}")),
            TypeRef::Wake => Err("the Zig emitter decodes no wake".to_owned()),
            ty => self.decoded_value(ty, &member),
        }
    }

    /// The Zig value of `value`, a C member of type `ty`.
    fn decoded_value(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) => value.to_owned(),
            TypeRef::NativePointer => format!("{value}.?"),
            TypeRef::String | TypeRef::Json => format!("support.slice({value})"),
            TypeRef::WebObject => format!("@fromBackingInt({value})"),
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String | TypeRef::Json => format!("support.optionalSlice({value})"),
                TypeRef::ErrorKind => format!("support.errorOf({value})"),
                TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                    format!("if ({value} == 0) null else .{{ .handle = {value} }}")
                }
                // C's null pointer is Zig's null already.
                TypeRef::NativePointer => value.to_owned(),
                TypeRef::NativeId(_) => format!("if ({value} == 0) null else {value}"),
                TypeRef::WebObject => format!("if ({value} == 0) null else @as(WebObject, @fromBackingInt({value}))"),
                TypeRef::Ref(id) if self.model.ty(id)?.kind.is_platform_newtype() => {
                    format!("if ({value} == 0) null else @as({}, @fromBackingInt({value}))", names::ty(id))
                }
                other => return Err(format!("the Zig emitter decodes no optional {other:?} without a bit")),
            },
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Newtype { .. } => format!("@fromBackingInt({value})"),
                    TypeKind::Flags { .. } => format!("@bitCast({value})"),
                    TypeKind::Object { .. } => format!(".{{ .handle = {value} }}"),
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        let attempt = if self.decode_fails(ty)? { "try " } else { "" };
                        format!("{attempt}{}.fromC({value})", names::ty(id))
                    }
                    _ => return Err(format!("the Zig emitter decodes no `{id}`")),
                }
            }
            other => return Err(format!("the Zig emitter decodes no {other:?}")),
        })
    }

    /// The Zig value of a callback's C parameter `value` of `ty`: an
    /// optional value but an object or text is a pointer, null for none.
    fn callback_value(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        if let TypeRef::Optional(inner) = ty
            && !c_abi::holds_none(self.model, inner)?
        {
            let decoded = self.decoded_value(inner, &format!("{value}.*"))?;
            return Ok(format!("if ({value} == null) null else {decoded}"));
        }
        // A sized record or union comes behind a pointer.
        if let CType::Pointer { .. } = c_abi::value(self.model, ty, Place::CallbackParam)? {
            return self.decoded_value(ty, &format!("{value}.*"));
        }
        self.decoded_value(ty, value)
    }

    /// Whether a value of `ty`'s Zig form has its C form's layout, so that a
    /// list of them crosses as it is.
    fn same_layout(&self, ty: &TypeRef) -> Result<bool, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::NativePointer | TypeRef::WebObject => true,
            TypeRef::Ref(id) => {
                matches!(
                    self.model.ty(id)?.kind,
                    TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. }
                )
            }
            _ => false,
        })
    }

    /// Whether decoding a C value of `ty` can fail: a union's kind may be
    /// one that this binding doesn't know, so a value that holds one but in
    /// a list, which decodes its items as they're read, can fail.
    fn decode_fails(&self, ty: &TypeRef) -> Result<bool, String> {
        fn walk(emitter: &Emitter<'_, '_>, ty: &TypeRef, seen: &mut Vec<String>) -> Result<bool, String> {
            Ok(match ty {
                TypeRef::Optional(inner) => walk(emitter, inner, seen)?,
                TypeRef::Ref(id) if !seen.contains(id) => {
                    seen.push(id.clone());
                    match &emitter.model.ty(id)?.kind {
                        TypeKind::Union { .. } => true,
                        TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                            let mut fails = false;
                            for field in fields {
                                // A fixed list decodes its items with its
                                // record.
                                fails |= match (&field.ty, &field.capacity) {
                                    (TypeRef::List(item), Some(_)) => walk(emitter, item, seen)?,
                                    (TypeRef::List(_), None) => false,
                                    (ty, _) => walk(emitter, ty, seen)?,
                                };
                            }
                            fails
                        }
                        _ => false,
                    }
                }
                _ => false,
            })
        }
        walk(self, ty, &mut Vec::new())
    }

    /// Whether `field` of record or options `def` is a view of a list that
    /// the library lends, `support.Strided`: a list of items whose Zig form
    /// isn't their C form, of a type that the binding decodes.
    fn strided(&self, def: &TypeDef, field: &Field) -> Result<bool, String> {
        Ok(match &field.ty {
            TypeRef::List(item) => {
                self.decoded.contains(&def.id) && field.capacity.is_none() && !self.same_layout(item)?
            }
            _ => false,
        })
    }

    /// Whether record, options or union `id` holds a list that the binding
    /// decodes as a view, itself or in a record or union that it holds,
    /// which leaves the type no C form of a caller's.
    fn lends_views(&self, id: &str) -> Result<bool, String> {
        let def = self.model.ty(id)?;
        let held = |ty: &TypeRef| match ty {
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::Ref(id) => self.lends_views(id),
                _ => Ok(false),
            },
            TypeRef::Ref(id) => self.lends_views(id),
            _ => Ok(false),
        };
        match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                for field in fields {
                    if self.strided(def, field)? || held(&field.ty)? {
                        return Ok(true);
                    }
                }
            }
            TypeKind::Union { variants, .. } => {
                for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                    if held(payload)? {
                        return Ok(true);
                    }
                }
            }
            _ => {}
        }
        Ok(false)
    }

    /// Whether `ty` is a registration.
    fn is_registration(&self, ty: &TypeRef) -> bool {
        let TypeRef::Ref(id) = ty else { return false };
        matches!(self.model.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. }))
    }

    /// Whether options `fields` hold a wake or a registration, whose user
    /// data the function that takes them gives C.
    fn holds_user_data(&self, fields: &[Field]) -> bool {
        fields.iter().any(|field| match &field.ty {
            TypeRef::Wake => true,
            TypeRef::Optional(inner) => self.is_registration(inner),
            _ => false,
        })
    }

    /// Whether converting `field` to C needs memory for a list: a fixed
    /// list's items are the struct's own.
    fn field_needs_arena(&self, field: &Field) -> bool {
        match (&field.ty, &field.capacity) {
            (TypeRef::List(item), Some(_)) => self.needs_arena(item),
            (ty, _) => self.needs_arena(ty),
        }
    }

    /// Whether converting a value of `ty` to C needs memory for a list.
    fn needs_arena(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::List(item) => !self.same_layout(item).unwrap_or(false),
            TypeRef::Optional(inner) => self.needs_arena(inner),
            TypeRef::Ref(id) => match self.model.ty(id).map(|def| &def.kind) {
                Ok(TypeKind::Record { fields, .. }) => fields.iter().any(|field| self.field_needs_arena(field)),
                // The function that takes options converts their
                // registrations, as `toC` leaves them out.
                Ok(TypeKind::Options { fields, .. }) => fields.iter().any(|field| match &field.ty {
                    TypeRef::Optional(inner) if self.is_registration(inner) => false,
                    _ => self.field_needs_arena(field),
                }),
                // A registration holds its callback's rules too.
                Ok(TypeKind::Registration { callback, fields, .. }) => {
                    let rules = c_abi::rules_fields(self.model, callback).unwrap_or_default();
                    rules.iter().chain(fields).any(|field| self.field_needs_arena(field))
                }
                Ok(TypeKind::Union { variants, .. }) => variants
                    .iter()
                    .filter_map(|variant| variant.payload.as_ref())
                    .any(|payload| self.needs_arena(payload)),
                _ => false,
            },
            _ => false,
        }
    }

    /// The Zig type of a value of `ty`.
    fn zig_type(&self, ty: &TypeRef) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim_ty) => prim(*prim_ty).to_owned(),
            TypeRef::String | TypeRef::Json | TypeRef::Bytes => "[]const u8".to_owned(),
            TypeRef::List(item) => format!("[]const {}", self.zig_type(item)?),
            TypeRef::Optional(inner) => format!("?{}", self.zig_type(inner)?),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                if let Some(reason) = self.skipped_types.get(id) {
                    return Err(format!("`{id}` is left out: {reason}"));
                }
                if matches!(def.kind, TypeKind::Callback { .. }) {
                    return Err(format!("the Zig emitter passes the callback `{id}` only in its registration"));
                }
                names::ty(id)
            }
            TypeRef::NativePointer => "*anyopaque".to_owned(),
            TypeRef::NativeId(IdWidth::U32) => "u32".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "u64".to_owned(),
            TypeRef::WebObject => "WebObject".to_owned(),
            TypeRef::ErrorKind => "Error".to_owned(),
            TypeRef::Wake => "?Wake".to_owned(),
            TypeRef::Completion(_) => return Err("a completion is no value".to_owned()),
            TypeRef::Started(object) => self.zig_type(object)?,
        })
    }

    /// The Zig type of a list field of a fixed capacity, whose items' Zig
    /// form is their C form.
    fn fixed_type(&self, field: &Field) -> Result<Option<String>, String> {
        let (Some(capacity), TypeRef::List(item)) = (&field.capacity, &field.ty) else { return Ok(None) };
        // Other items convert one by one, each without memory of its own.
        let converts = match &**item {
            TypeRef::Ref(id) => matches!(
                self.model.ty(id)?.kind,
                TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. }
            ),
            _ => false,
        };
        if !self.same_layout(item)? && (!converts || self.needs_arena(item)) {
            return Err(format!("`{}`: the Zig emitter has no fixed list of {item:?} yet", field.name));
        }
        let len = &self.model.constant(capacity).ok_or_else(|| format!("no constant `{capacity}`"))?.c;
        Ok(Some(format!("support.Fixed({}, c.{len})", self.zig_type(item)?)))
    }

    fn union(&self, def: &TypeDef, variants: &[Variant]) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let c_type = format!("c.{}", def.c.name);
        let mut source = self.doc(&def.doc, &def.c.name, 0);
        let mut dump = vec![format!("pub const {name} = union({name}.Kind) {{")];
        let _ = writeln!(source, "pub const {name} = union({name}.Kind) {{");
        c_abi::union_members(self.model, def)?;
        for variant in variants {
            let extra = Extra { platforms: variant.platforms.as_deref(), ..Extra::default() };
            source.push_str(&docs::comment(self.model, &variant.doc, &extra, 4));
            let ident = names::ident(&variant.name);
            let ty = match &variant.payload {
                Some(payload) => self.zig_type(payload)?,
                None => "void".to_owned(),
            };
            let _ = writeln!(source, "    {ident}: {ty},");
            dump.push(format!("    {ident}: {ty},"));
        }
        let kind = def.c.kind.as_deref().ok_or_else(|| format!("`{}` has no C kind enum", def.id))?;
        let _ = write!(
            source,
            "\n    /// The kind of a {}.\n    ///\n    /// C: `{kind}`\n    pub const Kind = enum(u32) {{\n",
            words(&def.id)
        );
        dump.push("    pub const Kind = enum(u32) {".to_owned());
        for variant in variants {
            let ident = names::ident(&variant.name);
            let _ = writeln!(source, "        {ident} = c.{},", variant.c);
            dump.push(format!("        {ident} = {},", variant.value));
        }
        source.push_str("    };\n");
        dump.push("    };".to_owned());
        let arena =
            variants.iter().filter_map(|variant| variant.payload.as_ref()).any(|payload| self.needs_arena(payload));
        let (params, returns, doc) = if arena {
            (
                format!("self: {name}, arena: Allocator"),
                format!("Allocator.Error!{c_type}"),
                "The C value of `self`, whose lists are in memory of `arena`'s.",
            )
        } else {
            (format!("self: {name}"), c_type.clone(), "The C value of `self`.")
        };
        // A union that the library lends lists of views into its memory,
        // which a caller has no form of.
        if !self.lends_views(&def.id)? {
            let _ = writeln!(source, "\n    /// {doc}\n    pub fn toC({params}) {returns} {{");
            let _ = writeln!(source, "        var raw = std.mem.zeroes({c_type});");
            if matches!(def.kind, TypeKind::Union { sized: true, .. }) {
                let _ = writeln!(source, "        raw.size = @sizeOf({c_type});");
            }
            source.push_str("        raw.kind = @backingInt(std.meta.activeTag(self));\n        switch (self) {\n");
            for variant in variants {
                let ident = names::ident(&variant.name);
                match &variant.payload {
                    Some(payload) => {
                        let converted = self.to_c(payload, "payload")?;
                        let _ = writeln!(source, "            .{ident} => |payload| raw.data.{ident} = {converted},");
                    }
                    None => {
                        let _ = writeln!(source, "            .{ident} => {{}},");
                    }
                }
            }
            source.push_str("        }\n        return raw;\n    }\n");
            dump.push(format!("    pub fn toC({params}) {returns};"));
        }
        if self.decoded.contains(&def.id) {
            source.push_str(
                "\n    /// The value of `raw`, whose text, lists and handles stay the library's. A kind\n    /// that \
                 this binding doesn't know, of a newer library's, is `error.Failed`.\n",
            );
            let _ = writeln!(source, "    pub fn fromC(raw: {c_type}) error{{Failed}}!{name} {{");
            source.push_str(
                "        const kind = std.enums.fromInt(Kind, raw.kind) orelse return error.Failed;\n        return \
                 switch (kind) {\n",
            );
            for variant in variants {
                let ident = names::ident(&variant.name);
                match &variant.payload {
                    Some(payload) => {
                        let value = self.decoded_value(payload, &format!("raw.data.{ident}"))?;
                        let _ = writeln!(source, "            .{ident} => .{{ .{ident} = {value} }},");
                    }
                    None => {
                        let _ = writeln!(source, "            .{ident} => .{ident},");
                    }
                }
            }
            source.push_str("        };\n    }\n");
            dump.push(format!("    pub fn fromC(raw: {c_type}) error{{Failed}}!{name};"));
        }
        source.push_str("};\n");
        dump.push("};".to_owned());
        Ok(Item { source, dump })
    }

    fn callback(
        &self,
        def: &TypeDef,
        (method, method_doc): (&str, &Doc),
        params: &[Param],
        returns: Option<&TypeRef>,
        synchronous: bool,
    ) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let mut c_params = c_abi::callback_params(self.model, params)?;
        let out = c_abi::callback_out(self.model, def)?;
        c_params.extend(out.clone());
        // A synchronous callback with a result returns its status, and
        // writes its result.
        let returns_status = c_abi::callback_returns_status(def);
        let c_returns = if returns_status { "c.mln_status".to_owned() } else { "void".to_owned() };
        let returns_zig = match returns {
            Some(ty) => self.zig_type(ty)?,
            None => "void".to_owned(),
        };
        let method_ident = names::function(method);
        let mut zig_params = Vec::new();
        let mut types = Vec::new();
        let mut forwarded = Vec::new();
        let mut erased_params = Vec::new();
        let mut converted = Vec::new();
        for param in params {
            let ident = names::ident(&param.name);
            let (ty, value) = match &param.ty {
                // A list of records is the library's list view, read as it's
                // read, and any other list its items and their count.
                TypeRef::List(item_ty) => {
                    let item = self.zig_type(item_ty)?;
                    let view = match &**item_ty {
                        TypeRef::Ref(id) => self.model.ty(id)?.c.list.is_some(),
                        _ => false,
                    };
                    if view {
                        let ty = format!("support.Strided({item})");
                        let value = format!("{ty}.fromList({ident}.*)");
                        (ty, value)
                    } else if self.same_layout(item_ty)? {
                        let count =
                            param.c_count.as_deref().ok_or_else(|| format!("`{}` has no C count", param.name))?;
                        let count = names::ident(count);
                        (format!("[]const {item}"), format!("support.items({item}, {ident}, {count})"))
                    } else {
                        return Err(format!("the Zig emitter passes no list of {item_ty:?} to a callback yet"));
                    }
                }
                ty => (self.zig_type(ty)?, self.callback_value(ty, &ident)?),
            };
            // The erased call's parameter can't take the name of the
            // function that it calls.
            let erased = if ident == method_ident { format!("{ident}_arg") } else { ident.clone() };
            zig_params.push(format!("{ident}: {ty}"));
            erased_params.push(format!("{erased}: {ty}"));
            types.push(ty);
            forwarded.push(erased);
            converted.push(value);
        }
        let lent: Vec<String> =
            params.iter().filter(|param| param.pass == Pass::Lent).map(|param| format!("`{}`", param.name)).collect();
        let mut notes = Vec::new();
        if !lent.is_empty() {
            let verb = if lent.len() == 1 { "is" } else { "are" };
            notes.push(format!("{} {verb} valid only until the callback returns.", join_and(&lent)));
        }
        // An object given by value is the callback's to deinit.
        let given: Vec<String> = params
            .iter()
            .filter(|param| param.pass == Pass::Owned && matches!(&param.ty, TypeRef::Ref(id) if matches!(self.model.ty(id).map(|def| &def.kind), Ok(TypeKind::Object { .. }))))
            .map(|param| format!("`{}`", param.name))
            .collect();
        if !given.is_empty() {
            notes.push(format!("The callback owns {} and releases it once done.", join_and(&given)));
        }
        if synchronous {
            notes.push("The library waits for the callback to return.".to_owned());
        }
        if out.as_ref().is_some_and(|out| out.name == "out_response") {
            notes.push("The result needs to stay valid only until the callback returns.".to_owned());
        }
        let mut source =
            docs::comment(self.model, &def.doc, &Extra { notes, c: Some(&def.c.name), ..Extra::default() }, 0);
        let context_params = |params: &[String]| {
            let mut all = vec!["context: ?*anyopaque".to_owned()];
            all.extend(params.iter().cloned());
            all.join(", ")
        };
        let field = format!("{method_ident}: *const fn ({}) {returns_zig}", context_params(&zig_params));
        let _ = writeln!(source, "pub const {name} = struct {{\n    context: ?*anyopaque,");
        source.push_str(&docs::comment(self.model, method_doc, &Extra::default(), 4));
        let _ = writeln!(source, "    {field},");
        source.push_str(
            "    /// Runs once, after the library's last call, or when the function that\n    /// takes the \
             callback fails.\n    deinit: ?*const fn (context: ?*anyopaque) void = null,\n",
        );
        let typed: Vec<String> = std::iter::once("@TypeOf(context)".to_owned()).chain(types.iter().cloned()).collect();
        let call_args: Vec<String> =
            std::iter::once("support.unerase(Context, ptr)".to_owned()).chain(forwarded.iter().cloned()).collect();
        let _ = write!(
            source,
            "\n    /// The callback that calls `{method_ident}` with `context` and, once last,\n    /// `deinit(context)`.\n    pub fn init(\n        context: anytype,\n        comptime {method_ident}: fn ({}) {returns_zig},\n        comptime deinit: ?fn (@TypeOf(context)) void,\n    ) {name} {{\n        const Context = @TypeOf(context);\n        const Erased = struct {{\n            fn erasedCall({}) {returns_zig} {{\n                return {method_ident}({});\n            }}\n\n            fn erasedDeinit(ptr: ?*anyopaque) void {{\n                if (deinit) |function| function(support.unerase(Context, ptr));\n            }}\n        }};\n        return .{{\n            .context = support.erase(context),\n            .{method_ident} = Erased.erasedCall,\n            .deinit = if (deinit == null) null else Erased.erasedDeinit,\n        }};\n    }}\n",
            typed.join(", "),
            {
                let mut all = vec!["ptr: ?*anyopaque".to_owned()];
                all.extend(erased_params.iter().cloned());
                all.join(", ")
            },
            call_args.join(", "),
        );
        // The response is opaque, which only a single-item pointer can point
        // to.
        let trampoline_params: Vec<String> = c_params
            .iter()
            .map(|member| match &member.ty {
                CType::Pointer { to, .. } if member.name == "out_response" => {
                    format!("{}: ?*{}", names::ident(&member.name), ctype(to))
                }
                ty => format!("{}: {}", names::ident(&member.name), ctype(ty)),
            })
            .collect();
        let mut args = vec!["self.context".to_owned()];
        args.extend(converted);
        let call = format!("self.{method_ident}({})", args.join(", "));
        let body = match (returns, &out) {
            // The library copies the answer through its response.
            (Some(ty), Some(out)) if out.name == "out_response" => self.answer(def, ty, &call)?,
            (Some(ty), Some(out)) => {
                format!("{}.* = {};\n        return c.MLN_STATUS_OK;", names::ident(&out.name), self.to_c(ty, &call)?)
            }
            _ if returns_status => format!("{call};\n        return c.MLN_STATUS_OK;"),
            _ => format!("{call};"),
        };
        let _ = write!(
            source,
            "\n    fn trampoline({}) callconv(.c) {c_returns} {{\n        const self = support.callback({name}, user_data);\n        {body}\n    }}\n}};\n",
            trampoline_params.join(", "),
        );
        let dump = vec![
            format!("pub const {name} = struct {{"),
            "    context: ?*anyopaque,".to_owned(),
            format!("    {field},"),
            "    deinit: ?*const fn (context: ?*anyopaque) void = null,".to_owned(),
            format!(
                "    pub fn init(context: anytype, comptime {method_ident}: fn ({}) {returns_zig}, comptime deinit: ?fn \
                 (@TypeOf(context)) void) {name};",
                typed.join(", ")
            ),
            "};".to_owned(),
        ];
        Ok(Item { source, dump })
    }

    /// The trampoline's statements that answer synchronous callback `def`
    /// through its response with `call`'s result of `ty`: each item of a
    /// list pushed, or the value set, as C copies them.
    fn answer(&self, def: &TypeDef, ty: &TypeRef, call: &str) -> Result<String, String> {
        let (function, _, answering) = c_abi::response_function(self.model, def)?;
        let (item, mut body) = match answering {
            c_abi::Answering::Push => {
                let TypeRef::List(item) = ty else { return Err(format!("`{}` pushes no list", def.id)) };
                (&**item, format!("const result = {call};\n        for (result) |item| {{\n"))
            }
            c_abi::Answering::Set => (ty, format!("const value = {call};\n")),
        };
        let pad = if answering == c_abi::Answering::Push { "            " } else { "        " };
        let value = if answering == c_abi::Answering::Push { "item" } else { "value" };
        // What the C value points to lives in an arena until it's copied.
        let converted = if self.needs_arena(item) {
            body = format!(
                "var arena_state: std.heap.ArenaAllocator = .init(std.heap.c_allocator);\n        defer \
                 arena_state.deinit();\n        const arena = arena_state.allocator();\n        {body}"
            );
            format!("{} catch return c.MLN_STATUS_FAILED", self.to_c(item, value)?.trim_start_matches("try "))
        } else {
            match item {
                TypeRef::Optional(inner) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                    format!("support.optionalView({value})")
                }
                item => self.to_c(item, value)?,
            }
        };
        // C takes a pushed item, and a set value that is a sized record, by
        // pointer.
        let by_pointer = answering == c_abi::Answering::Push
            || matches!(item, TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Record { sized: true, .. }));
        let argument = if by_pointer { "&raw" } else { "raw" };
        let _ = write!(
            body,
            "{pad}const raw = {converted};\n{pad}const status = c.{function}(out_response, {argument}, null);\n{pad}if \
             (status != c.MLN_STATUS_OK) return status;\n"
        );
        if answering == c_abi::Answering::Push {
            body.push_str("        }\n");
        }
        body.push_str("        return c.MLN_STATUS_OK;");
        Ok(body)
    }

    fn registration(
        &self,
        def: &TypeDef,
        callback: &str,
        optional_callback: bool,
        fields: &[Field],
    ) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let c_type = format!("c.{}", def.c.name);
        let callback_def = self.model.ty(callback)?;
        let TypeKind::Callback { synchronous, .. } = callback_def.kind else {
            return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
        };
        if let Some(reason) = self.skipped_types.get(callback) {
            return Err(format!("`{callback}` is left out: {reason}"));
        }
        c_abi::registration_members(self.model, callback, synchronous, fields)?;
        let rules = c_abi::rules_fields(self.model, callback)?;
        let callback_type = names::ty(callback);
        let field = names::ident(REGISTRATION_CALLBACK);
        let mut source = self.doc(&def.doc, &def.c.name, 0);
        let mut dump = vec![format!("pub const {name} = struct {{")];
        if optional_callback {
            let _ = writeln!(
                source,
                "pub const {name} = struct {{\n    /// The callback that the library calls, or null for none.\n    \
                 {field}: ?{callback_type} = null,"
            );
            dump.push(format!("    {field}: ?{callback_type} = null,"));
        } else if rules.is_empty() {
            let _ = writeln!(
                source,
                "pub const {name} = struct {{\n    /// The callback that the library calls.\n    {field}: {callback_type},"
            );
            dump.push(format!("    {field}: {callback_type},"));
        } else {
            let _ = writeln!(
                source,
                "pub const {name} = struct {{\n    /// The callback that the library calls, or null for the rules that \
                 follow,\n    /// which stand in for it.\n    {field}: ?{callback_type} = null,"
            );
            dump.push(format!("    {field}: ?{callback_type} = null,"));
        }
        if !synchronous {
            source.push_str(
                "    /// The queue whose dispatch runs the callback and its `deinit`, or null to\n    /// run them on \
                 the library's threads.\n    queue: ?DeliveryQueue = null,\n",
            );
            dump.push("    queue: ?DeliveryQueue = null,".to_owned());
        }
        // The rules have defaults, as a registration with a callback ignores
        // them.
        for (field, rule) in rules.iter().map(|field| (field, true)).chain(fields.iter().map(|field| (field, false))) {
            source.push_str(&docs::comment(self.model, &field.doc, &Extra::default(), 4));
            let ident = names::ident(&field.name);
            let ty = self.zig_type(&field.ty)?;
            let default =
                if rule { self.default(&field.ty, true).unwrap_or("") } else { self.default(&field.ty, false)? };
            let _ = writeln!(source, "    {ident}: {ty}{default},");
            dump.push(format!("    {ident}: {ty}{default},"));
        }
        let arena = self.needs_arena(&TypeRef::Ref(def.id.clone()));
        let params = if arena { format!("self: {name}, arena: Allocator") } else { format!("self: {name}") };
        let _ = writeln!(
            source,
            "\n    /// Moves the registration into a C registration for a call. Its user data,\n    /// in memory of \
             `std.heap.c_allocator`'s, owns the callback from then on:\n    /// the C API releases it, or the caller \
             with `support.releaseUserData`\n    /// when the function that takes it fails.\n    pub fn \
             intoC({params}) Allocator.Error!{c_type} {{\n        var raw = std.mem.zeroes({c_type});\n        \
             raw.size = @sizeOf({c_type});"
        );
        for field in fields {
            self.field_to_c(def, field, &mut source)?;
        }
        if optional_callback {
            // A registration without a callback carries no user data or
            // queue.
            let queue = if synchronous { "" } else { "            raw.queue = DeliveryQueue.handleOf(self.queue);\n" };
            let _ = writeln!(
                source,
                "        if (self.{field}) |{field}| {{\n            raw.{field} = {callback_type}.trampoline;\n            \
                 raw.user_data = try support.userData({field});\n            raw.release_user_data = \
                 support.releaseUserData;\n{queue}        }}"
            );
        } else if rules.is_empty() {
            let _ = writeln!(
                source,
                "        raw.{field} = {callback_type}.trampoline;\n        raw.user_data = try \
                 support.userData(self.{field});\n        raw.release_user_data = support.releaseUserData;"
            );
        } else {
            let _ = writeln!(
                source,
                "        if (self.{field}) |{field}| {{\n            raw.{field} = {callback_type}.trampoline;\n            \
                 raw.user_data = try support.userData({field});\n            raw.release_user_data = \
                 support.releaseUserData;\n            return raw;\n        }}"
            );
            for rule in &rules {
                self.field_to_c(def, rule, &mut source)?;
            }
        }
        if !synchronous && !optional_callback {
            source.push_str("        raw.queue = DeliveryQueue.handleOf(self.queue);\n");
        }
        source.push_str("        return raw;\n    }\n};\n");
        dump.push(format!("    pub fn intoC({params}) Allocator.Error!{c_type};"));
        dump.push("};".to_owned());
        Ok(Item { source, dump })
    }

    fn object(&self, def: &TypeDef, phases: Phases) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let mut source = self.doc(&def.doc, &def.c.name, 0);
        let mut dump = vec![format!("pub const {name} = struct {{")];
        let _ = writeln!(
            source,
            "pub const {name} = struct {{\n    /// The C API's handle.\n    handle: c.{},",
            def.c.name
        );
        dump.push(format!("    handle: c.{},", def.c.name));
        // The object's own module's functions, then those of impls in other
        // modules.
        let extensions = self
            .model
            .api
            .functions
            .iter()
            .filter(|function| function.owner.as_deref() == Some(def.id.as_str()) && function.module != def.module)
            .map(ModuleFunction::Function);
        for entry in c_abi::module_functions(self.model, &def.module).into_iter().chain(extensions) {
            let item = match entry {
                ModuleFunction::Function(function) if function.owner.as_deref() == Some(def.id.as_str()) => {
                    // A method that the binding leaves out leaves its object
                    // in; `plan` records why.
                    match self.function(function, 4) {
                        Ok(item) if !self.skipped_functions.contains_key(&function.id) => item,
                        _ => continue,
                    }
                }
                ModuleFunction::Release(owner) if owner.id == def.id && phases == Phases::One => self.deinit(def)?,
                _ => continue,
            };
            source.push('\n');
            source.push_str(&item.source);
            dump.extend(item.dump);
        }
        source.push_str("};\n");
        dump.push("};".to_owned());
        Ok(Item { source, dump })
    }

    /// A single-phase object's `deinit`, which releases its handle.
    fn deinit(&self, def: &TypeDef) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let release = def.c.release.as_deref().ok_or_else(|| format!("`{}` has no C release", def.id))?;
        let body = def.doc.sections.release.clone().unwrap_or_default();
        let doc = Doc { summary: format!("Releases the {}.", words(&def.id)), body, ..Doc::default() };
        let mut source = self.doc(&doc, release, 4);
        let _ = writeln!(source, "    pub fn deinit(self: {name}) void {{\n        c.{release}(self.handle);\n    }}");
        Ok(Item { source, dump: vec![format!("    pub fn deinit(self: {name}) void;")] })
    }

    /// The namespace of `module`'s free functions.
    fn namespace(&self, module: &str, doc: &Doc, functions: &[&Function]) -> Result<Item, String> {
        let mut source = docs::comment(self.model, doc, &Extra::default(), 0);
        let _ = writeln!(source, "pub const {module} = struct {{");
        let mut dump = vec![format!("pub const {module} = struct {{")];
        for (index, function) in functions.iter().enumerate() {
            if index > 0 {
                source.push('\n');
            }
            let item = self.function(function, 4)?;
            source.push_str(&item.source);
            dump.extend(item.dump);
        }
        source.push_str("};\n");
        dump.push("};".to_owned());
        Ok(Item { source, dump })
    }

    /// The phases of `ty`, when it is an object.
    fn object_phases(&self, ty: &TypeRef) -> Result<Option<Phases>, String> {
        let TypeRef::Ref(id) = ty else { return Ok(None) };
        Ok(match self.model.ty(id)?.kind {
            TypeKind::Object { phases } => Some(phases),
            _ => None,
        })
    }

    /// The wrapper of `function`, at `indent` spaces.
    fn function(&self, function: &Function, indent: usize) -> Result<Item, String> {
        let signature = c_abi::signature(self.model, function)?;
        let pad = " ".repeat(indent);
        let body_pad = " ".repeat(indent + 4);
        if let (c_abi::Returns::Value(_), Some(result)) = (&signature.returns, &function.result) {
            let returns = self.zig_type(result)?;
            let name = names::function(&function.name);
            let header = format!("pub fn {name}() {returns}");
            let extra = Extra { platforms: function.platforms.as_deref(), c: Some(&function.c), ..Extra::default() };
            let mut source = docs::comment(self.model, &function.doc, &extra, indent);
            let value = self.decoded_value(result, &format!("c.{}()", function.c))?;
            let _ = writeln!(source, "{pad}{header} {{\n{body_pad}return {value};\n{pad}}}");
            return Ok(Item { source, dump: vec![format!("{pad}{header};")] });
        }
        let mut params = Vec::new();
        let mut statements = Vec::new();
        let mut args = Vec::new();
        let mut arena = false;
        let mut allocates = false;
        let queued: Vec<&str> =
            c_abi::queued_registrations(self.model, function)?.iter().map(|param| param.name.as_str()).collect();
        // An object result other than a constructor's is a new handle, which
        // the library can fail to make when its table is full.
        let new_object = match (&function.role, &function.result) {
            (Role::Constructor, _) | (_, None) => None,
            (_, Some(TypeRef::Optional(inner))) => self.object_phases(inner)?,
            (_, Some(result)) => self.object_phases(result)?,
        };
        // So is a result that holds a union, whose kind may be one that this
        // binding doesn't know.
        let decode_fails = match &function.result {
            Some(TypeRef::Completion(_) | TypeRef::Started(_) | TypeRef::List(_)) | None => false,
            Some(result) => self.decode_fails(result)?,
        };
        let fallible = function.fallible || !queued.is_empty() || new_object.is_some() || decode_fails;
        if let Some(owner) = &function.owner
            && function.role != Role::Constructor
        {
            params.push(format!("self: {}", names::ty(owner)));
            args.push("self.handle".to_owned());
        }
        for param in &function.params {
            let ident = names::ident(&param.name);
            let ty = self.zig_type(&param.ty)?;
            params.push(format!("{ident}: {ty}"));
            let raw = format!("raw_{}", param.name);
            match &param.ty {
                TypeRef::List(_) | TypeRef::Bytes => {
                    let (mut pointer, length, converts) = self.list_to_c(&param.ty, &ident, &raw)?;
                    if let TypeRef::List(item) = &param.ty
                        && converts.is_empty()
                    {
                        // A tuple's field has no result type to cast to.
                        let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                        pointer = format!("@as([*c]const {c_item}, {pointer})");
                    }
                    if !converts.is_empty() {
                        arena = true;
                        statements.push(converts.trim().replace("\n        ", "\n"));
                    }
                    args.push(pointer);
                    args.push(length);
                }
                TypeRef::Ref(id) => {
                    let def = self.model.ty(id)?;
                    match &def.kind {
                        TypeKind::Registration { .. } => {
                            allocates = true;
                            let with = if self.needs_arena(&param.ty) {
                                arena = true;
                                "arena"
                            } else {
                                ""
                            };
                            statements.push(format!("const {raw} = try {ident}.intoC({with});"));
                            if fallible {
                                statements.push(format!("errdefer support.releaseUserData({raw}.user_data);"));
                            }
                            args.push(format!("&{raw}"));
                        }
                        TypeKind::Record { sized: false, .. } => {
                            if self.needs_arena(&param.ty) {
                                arena = true;
                            }
                            args.push(self.to_c(&param.ty, &ident)?);
                        }
                        TypeKind::Options { fields, .. } if self.holds_user_data(fields) => {
                            if self.needs_arena(&param.ty) {
                                arena = true;
                            }
                            allocates = true;
                            statements.push(format!("var {raw} = {};", self.to_c(&param.ty, &ident)?));
                            // Each wake's and registration's user data is the
                            // caller's until the call succeeds.
                            for field in fields {
                                let member = names::ident(&field.name);
                                if field.ty == TypeRef::Wake {
                                    statements.push(format!(
                                        "if ({ident}.{member}) |wake| {raw}.{member} = try wake.intoC();"
                                    ));
                                    statements
                                        .push(format!("errdefer support.releaseUserData({raw}.{member}.user_data);"));
                                } else if let TypeRef::Optional(inner) = &field.ty
                                    && self.is_registration(inner)
                                {
                                    let with = if self.needs_arena(inner) {
                                        arena = true;
                                        "arena"
                                    } else {
                                        ""
                                    };
                                    let TypeRef::Ref(id) = &**inner else { continue };
                                    let c_type = &self.model.ty(id)?.c.name;
                                    let held = format!("{raw}_{}", field.name);
                                    statements.push(format!("var {held}: c.{c_type} = undefined;"));
                                    statements.push(format!(
                                        "if ({ident}.{member}) |registration| {{\n    {held} = try \
                                         registration.intoC({with});\n    {raw}.{member} = &{held};\n}}"
                                    ));
                                    statements.push(format!(
                                        "errdefer if ({raw}.{member} != null) support.releaseUserData({held}.user_data);"
                                    ));
                                }
                            }
                            args.push(format!("&{raw}"));
                        }
                        TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                            if self.needs_arena(&param.ty) {
                                arena = true;
                            }
                            statements.push(format!("const {raw} = {};", self.to_c(&param.ty, &ident)?));
                            args.push(format!("&{raw}"));
                        }
                        // A tuple's field has no result type to cast to.
                        TypeKind::Flags { .. } => {
                            args.push(format!("@as(c.{}, {})", def.c.name, self.to_c(&param.ty, &ident)?));
                        }
                        _ => args.push(self.to_c(&param.ty, &ident)?),
                    }
                }
                TypeRef::Optional(inner) => match &**inner {
                    TypeRef::String | TypeRef::Json => args.push(format!("support.optionalView({ident})")),
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                        args.push(format!("if ({ident}) |value| value.handle else 0"));
                    }
                    inner @ (TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject) => {
                        args.push(optional_platform_object_to_c(inner, &ident));
                    }
                    TypeRef::Ref(id) if self.model.ty(id)?.kind.is_platform_newtype() => {
                        args.push(format!("if ({ident}) |value| @backingInt(value) else 0"));
                    }
                    inner => {
                        // A pointer to the C value, null for none.
                        if self.needs_arena(inner) {
                            arena = true;
                        }
                        let c_type = ctype(&c_abi::value(self.model, inner, Place::Field)?);
                        let converted = self.to_c(inner, "value")?;
                        statements
                            .push(format!("const {raw}: ?{c_type} = if ({ident}) |value| {converted} else null;"));
                        args.push(format!("if ({raw}) |*value| value else null"));
                    }
                },
                ty => args.push(self.to_c(ty, &ident)?),
            }
        }
        let mut returns = "void".to_owned();
        let mut ending = None;
        let mut text = false;
        let mut notes = Vec::new();
        let mut retired: Vec<String> = Vec::new();
        if function.consumes {
            retired.push("`self`".to_owned());
        }
        retired.extend(
            function
                .params
                .iter()
                .filter(|param| param.pass == Pass::Consumed)
                .map(|param| format!("`{}`", names::ident(&param.name))),
        );
        if let Some((last, others)) = retired.split_last() {
            let names = if others.is_empty() { last.clone() } else { format!("{} and {last}", others.join(", ")) };
            notes.push(format!("The call retires {names} whatever it returns."));
        }
        if function.retires {
            notes.push(
                "The call retires `self` once it succeeds, and leaves it to call again after a failure.".to_owned(),
            );
        }
        match &function.result {
            None => {}
            // A dispose's completion stays with C, which retires the handle
            // once the teardown ends.
            Some(TypeRef::Completion(None)) if function.role == Role::Dispose => {}
            Some(TypeRef::Completion(value)) => {
                let value = match value.as_deref() {
                    // Text and bytes are both `[]const u8`, which a
                    // completion decodes as text.
                    Some(TypeRef::Bytes) => return Err("the Zig emitter has no completion of bytes yet".to_owned()),
                    Some(value) => self.zig_type(value)?,
                    None => "void".to_owned(),
                };
                allocates = true;
                if function.execution == Execution::Command {
                    notes.push("`completion` may be null when the caller doesn't need the result.".to_owned());
                    params.push(format!("completion: ?Completion({value})"));
                    statements
                        .push("const raw_completion = if (completion) |value| try value.intoC() else null;".to_owned());
                    if fallible {
                        statements.push(
                            "errdefer if (raw_completion) |raw| support.releaseUserData(raw.user_data);".to_owned(),
                        );
                    }
                    args.push("if (raw_completion) |*raw| raw else null".to_owned());
                } else {
                    params.push(format!("completion: Completion({value})"));
                    statements.push("const raw_completion = try completion.intoC();".to_owned());
                    if fallible {
                        statements.push("errdefer support.releaseUserData(raw_completion.user_data);".to_owned());
                    }
                    args.push("&raw_completion".to_owned());
                }
            }
            Some(TypeRef::Started(object)) => {
                returns = self.zig_type(object)?;
                let c_type = ctype(&c_abi::value(self.model, object, Place::Field)?);
                allocates = true;
                notes.push("Returns the new object at once; `completion` runs once it's ready.".to_owned());
                params.push("completion: Completion(void)".to_owned());
                statements.push(format!("var out: {c_type} = 0;"));
                statements.push("const raw_completion = try completion.intoC();".to_owned());
                if fallible {
                    statements.push("errdefer support.releaseUserData(raw_completion.user_data);".to_owned());
                }
                args.push("&out".to_owned());
                args.push("&raw_completion".to_owned());
                ending = Some("return .{ .handle = out };".to_owned());
            }
            Some(TypeRef::List(item)) if function.result_len.is_some() => {
                // The caller's array, as long as the list parameter.
                if !fallible {
                    return Err("the Zig emitter writes no caller's array of an infallible function yet".to_owned());
                }
                if !self.same_layout(item)? {
                    return Err(format!("the Zig emitter writes no list of {item:?} to the caller's array yet"));
                }
                let word = c_abi::result_word(self.model, function)?;
                let ident = names::ident(word);
                let input = names::ident(function.result_len.as_deref().unwrap_or_default());
                let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                params.push(format!("{ident}: []{}", self.zig_type(item)?));
                statements.push(format!("if ({ident}.len != {input}.len) return error.InvalidArgument;"));
                args.push(format!("@as([*c]{c_item}, @ptrCast({ident}.ptr))"));
                notes.push(format!("`{ident}` holds as many values as `{input}`, which the call writes."));
            }
            Some(TypeRef::List(item)) => {
                let TypeRef::Ref(id) = &**item else {
                    return Err(format!("the Zig emitter returns no list of {item:?}"));
                };
                let def = self.model.ty(id)?;
                let view = def.c.list.as_deref().ok_or_else(|| format!("`{id}` has no C list view"))?;
                returns = format!("support.Strided({})", self.zig_type(item)?);
                statements.push(format!("var out = std.mem.zeroes(c.{view});"));
                statements.push(format!("out.size = @sizeOf(c.{view});"));
                args.push("&out".to_owned());
                ending = Some("return .fromList(out);".to_owned());
            }
            Some(TypeRef::String | TypeRef::Json) => {
                if !fallible {
                    return Err("the Zig emitter returns no text of an infallible function yet".to_owned());
                }
                text = true;
                allocates = true;
                returns = "[]u8".to_owned();
            }
            Some(TypeRef::Optional(inner)) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                return Err("the Zig emitter returns no optional text yet".to_owned());
            }
            Some(result @ (TypeRef::Prim(_) | TypeRef::Ref(_) | TypeRef::Optional(_))) => {
                let (value, optional) = match result {
                    TypeRef::Optional(inner) => (&**inner, true),
                    value => (value, false),
                };
                returns = self.zig_type(result)?;
                let c_type = match value {
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                        format!("c.{}", self.model.ty(id)?.c.name)
                    }
                    value => ctype(&c_abi::value(self.model, value, Place::Field)?),
                };
                let decoded = match value {
                    TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                        TypeKind::Object { .. } => {
                            statements.push(format!("var out: {c_type} = 0;"));
                            if optional {
                                "if (out == 0) null else .{ .handle = out }".to_owned()
                            } else {
                                ".{ .handle = out }".to_owned()
                            }
                        }
                        TypeKind::Record { sized, .. }
                        | TypeKind::Options { sized, .. }
                        | TypeKind::Union { sized, .. } => {
                            statements.push(format!("var out = std.mem.zeroes({c_type});"));
                            if *sized {
                                statements.push(format!("out.size = @sizeOf({c_type});"));
                            }
                            self.decoded_value(value, "out")?
                        }
                        TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. } => {
                            statements.push(format!("var out = std.mem.zeroes({c_type});"));
                            self.decoded_value(value, "out")?
                        }
                        _ => return Err(format!("the Zig emitter returns no `{id}`")),
                    },
                    value => {
                        statements.push(format!("var out = std.mem.zeroes({c_type});"));
                        self.decoded_value(value, "out")?
                    }
                };
                args.push("&out".to_owned());
                let has = optional && !c_abi::holds_none(self.model, value)?;
                if has {
                    statements.push("var has = false;".to_owned());
                    args.push("&has".to_owned());
                    ending = Some(format!("return if (has) {decoded} else null;"));
                } else {
                    ending = Some(format!("return {decoded};"));
                }
            }
            Some(other) => return Err(format!("the Zig emitter returns no {other:?}")),
        }
        if text || arena {
            params.insert(
                usize::from(params.first().is_some_and(|first| first.starts_with("self:"))),
                "allocator: Allocator".to_owned(),
            );
        }
        if fallible {
            params.push("diagnostic: ?*Diagnostic".to_owned());
        }
        let expected = signature.params.len() - 1 - usize::from(text) * 3;
        if args.len() != expected {
            return Err(format!(
                "`{}`: the Zig emitter passes {} arguments where C takes {expected}",
                function.id,
                args.len()
            ));
        }
        let errors = match (fallible, allocates || arena) {
            (true, true) => "(Error || Allocator.Error)!",
            (true, false) => "Error!",
            (false, true) => "Allocator.Error!",
            (false, false) => "",
        };
        let name = names::function(&function.name);
        let header = format!("pub fn {name}({}) {errors}{returns}", params.join(", "));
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
        if text {
            notes.push("The caller frees the result with `allocator`.".to_owned());
        }
        // An object that its methods retire has no deinit: one of them ends
        // it.
        let result_object = match &function.result {
            Some(TypeRef::Optional(inner)) => Some(&**inner),
            result => result.as_ref(),
        };
        let retiring: Vec<String> = match result_object {
            Some(TypeRef::Ref(id)) if new_object.is_some() => self
                .model
                .api
                .functions
                .iter()
                .filter(|method| method.retires && method.owner.as_ref() == Some(id))
                .map(|method| format!("`{}`", names::function(&method.name)))
                .collect(),
            _ => Vec::new(),
        };
        match new_object {
            Some(_) if !retiring.is_empty() => {
                notes.push(format!("The caller ends the result with {}.", retiring.join(" or ")));
            }
            Some(Phases::One) => notes.push("The caller deinits the result.".to_owned()),
            Some(Phases::Two) => notes.push("The caller disposes of the result.".to_owned()),
            None => {}
        }
        if c_abi::lent_result(self.model, function) {
            let what = if function.result.as_ref().is_some_and(|result| c_abi::holds_handle(self.model, result)) {
                "text, bytes, lists and objects"
            } else {
                "text, bytes and lists"
            };
            let enders: Vec<String> = self
                .model
                .api
                .functions
                .iter()
                .filter(|method| method.retires && method.owner.is_some() && method.owner == function.owner)
                .map(|method| format!("`{}`", names::function(&method.name)))
                .collect();
            let ends = if enders.is_empty() {
                "`self` is released".to_owned()
            } else {
                format!("{} ends `self`", enders.join(" or "))
            };
            notes.push(format!(
                "The result borrows its {what} from the library until the next call of this function on `self`, \
                 from any thread, or until {ends}, so make one such call at a time."
            ));
        }
        if function.thread_bound {
            notes.push(
                "`self` belongs to the first thread that calls one of its thread-bound functions, until it's \
                 released: a call from another thread fails with `error.WrongThread`."
                    .to_owned(),
            );
        }
        if function.role == Role::Dispose && function.result.is_some() {
            notes.push(
                "The functions that take `self` after a release take it until the teardown that this starts ends. A \
                 dispose while a release or dispose is pending leaves `self` to that teardown."
                    .to_owned(),
            );
        }
        if function.after_release {
            notes.push(
                "It takes `self` while a release or dispose of it is pending, until the teardown that it started ends."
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
        let mut source = docs::comment(self.model, &function.doc, &extra, indent);
        let _ = writeln!(source, "{pad}{header} {{");
        if arena {
            let _ = writeln!(
                source,
                "{body_pad}var arena_state: std.heap.ArenaAllocator = .init(allocator);\n{body_pad}defer \
                 arena_state.deinit();\n{body_pad}const arena = arena_state.allocator();"
            );
        }
        for statement in &statements {
            for line in statement.lines() {
                let _ = writeln!(source, "{body_pad}{line}");
            }
        }
        let c_function = format!("c.{}", function.c);
        let tuple = tuple(&args);
        if text {
            let _ =
                writeln!(source, "{body_pad}return support.readText(allocator, {c_function}, {tuple}, diagnostic);");
        } else if fallible {
            let _ = writeln!(source, "{body_pad}try support.call({c_function}, {tuple}, diagnostic);");
        } else {
            let _ = writeln!(source, "{body_pad}support.callInfallible(\"{}\", {c_function}, {tuple});", function.c);
        }
        if let Some(ending) = ending {
            let _ = writeln!(source, "{body_pad}{ending}");
        }
        let _ = writeln!(source, "{pad}}}");
        Ok(Item { source, dump: vec![format!("{pad}{header};")] })
    }
}

/// The C value of `value`, an optional Zig platform object of `inner`: null
/// or 0 for none.
fn optional_platform_object_to_c(inner: &TypeRef, value: &str) -> String {
    match inner {
        // Zig's null pointer is C's.
        TypeRef::NativePointer => value.to_owned(),
        TypeRef::WebObject => format!("if ({value}) |value| @backingInt(value) else 0"),
        _ => format!("{value} orelse 0"),
    }
}

/// `.{ a, b }`, as `zig fmt` writes a tuple.
fn tuple(args: &[String]) -> String {
    match args {
        [] => ".{}".to_owned(),
        [one] => format!(".{{{one}}}"),
        _ => format!(".{{ {} }}", args.join(", ")),
    }
}

/// A primitive's Zig type.
fn prim(prim: Prim) -> &'static str {
    match prim {
        Prim::Bool => "bool",
        Prim::U8 => "u8",
        Prim::U16 => "u16",
        Prim::U32 => "u32",
        Prim::U64 => "u64",
        Prim::I8 => "i8",
        Prim::I16 => "i16",
        Prim::I32 => "i32",
        Prim::I64 => "i64",
        Prim::F32 => "f32",
        Prim::F64 => "f64",
        Prim::Usize => "usize",
    }
}

/// A C type as translate-c names it in Zig.
fn ctype(ty: &CType) -> String {
    match ty {
        CType::Scalar("char", _) => "u8".to_owned(),
        CType::Scalar(_, rust) => (*rust).to_owned(),
        CType::Named(name) => format!("c.{name}"),
        CType::Array { of, len } => format!("[c.{len}]{}", ctype(of)),
        CType::Void => "anyopaque".to_owned(),
        CType::Pointer { to, mutable } => match (&**to, mutable) {
            (CType::Void, true) => "?*anyopaque".to_owned(),
            (CType::Void, false) => "?*const anyopaque".to_owned(),
            (to, true) => format!("[*c]{}", ctype(to)),
            (to, false) => format!("[*c]const {}", ctype(to)),
        },
    }
}

const HEADER: &str = "//! MapLibre Native for Zig: the binding of mln-rs's C API.
//!
//! Generated from mln-rs's binding model by `binding-gen emit zig`; don't edit
//! it.
//!
//! The types and constants are declared here, and each module's free
//! functions in a namespace of its name, such as `logging`. An object holds
//! its C handle. A function that can fail returns an error of `Error` and
//! takes an optional `*Diagnostic` last, which receives the library's
//! message. Callbacks and completions run on the library's threads, or in the
//! dispatch of the `DeliveryQueue` that they name, on a thread of yours.

const std = @import(\"std\");
const Allocator = std.mem.Allocator;

const c = @import(\"c\");
const support = @import(\"support\");

pub const Error = support.Error;
pub const Diagnostic = support.Diagnostic;
pub const DeliveryQueue = support.DeliveryQueue;
pub const Wake = support.Wake;
pub const Completion = support.Completion;
pub const WebObject = support.WebObject;
pub const Strided = support.Strided;
pub const checkVersion = support.checkVersion;
";

const ERRORS_HEADER: &str = "//! The errors of the Zig binding of mln-rs's C API: one for each failing
//! status. `support` re-exports them, as the binding does.
//!
//! Generated from mln-rs's binding model by `binding-gen emit zig`; don't edit
//! it.

const c = @import(\"c\");
";

const DUMP_HEADER: &str = "// The public API of the Zig binding, from `binding-gen emit zig`: the
// declarations of its handwritten runtime, which the generated source
// re-exports as Error, Diagnostic, DeliveryQueue, Wake, Completion, WebObject,
// Strided and checkVersion, of its generated errors, and of its generated
// source, without their bodies.
";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;

    /// What the emitter writes for every kind of item, as the snapshot in
    /// tests/fixtures/surface/zig has it.
    #[test]
    #[cfg_attr(
        any(target_os = "android", target_env = "ohos"),
        ignore = "reads the fixtures, which the device's copy of this package lacks"
    )]
    fn the_fixture_surface_emits_its_snapshot() {
        let outputs: Vec<(PathBuf, String)> = emit(&snapshot::surface(), &snapshot::zig_support())
            .unwrap()
            .into_iter()
            .map(|output| (output.path, output.contents))
            .collect();
        snapshot::check_dir(&snapshot::fixtures().join("surface/zig"), &outputs);
    }

    #[test]
    fn the_support_dump_lists_public_declarations_without_bodies() {
        let source = "//! A file.\n\nconst std = @import(\"std\");\n\n/// An error.\npub const Error = error{\n    \
                      /// A doc.\n    Bad,\n};\n\npub fn call(\n    a: u32,\n    b: u32,\n) Error!void {\n    \
                      if (a == b) return error.Bad;\n    std.debug.print(\"{s}\", .{\"}\"});\n}\n\nfn hidden() void \
                      {}\n\npub const Box = struct {\n    value: u32 = 0,\n\n    pub fn get(self: Box) u32 {\n        \
                      return self.value;\n    }\n\n    fn private() void {}\n};\n\npub fn Of(comptime T: type) type \
                      {\n    return struct {\n        item: T,\n\n        pub const Self = @This();\n    };\n}\n";
        assert_eq!(
            support_api(source),
            [
                "pub const Error = error{",
                "    Bad,",
                "};",
                "pub fn call(a: u32, b: u32) Error!void;",
                "pub const Box = struct {",
                "    value: u32 = 0,",
                "    pub fn get(self: Box) u32;",
                "};",
                "pub fn Of(comptime T: type) type {",
                "    return struct {",
                "        item: T,",
                "        pub const Self = @This();",
                "    };",
                "}",
            ]
        );
    }

    #[test]
    fn c_types_take_translate_cs_names() {
        let cases = [
            (CType::Scalar("uint32_t", "u32"), "u32"),
            (CType::Scalar("char", "c_char"), "u8"),
            (CType::named("mln_buffer_view"), "c.mln_buffer_view"),
            (CType::Pointer { to: Box::new(CType::Void), mutable: true }, "?*anyopaque"),
            (
                CType::Pointer { to: Box::new(CType::named("mln_completion")), mutable: false },
                "[*c]const c.mln_completion",
            ),
        ];
        for (ty, expected) in cases {
            assert_eq!(ctype(&ty), expected);
        }
    }

    #[test]
    fn tuples_take_zig_fmts_spacing() {
        let args = |items: &[&str]| items.iter().map(|item| (*item).to_owned()).collect::<Vec<_>>();
        assert_eq!(tuple(&args(&[])), ".{}");
        assert_eq!(tuple(&args(&["a"])), ".{a}");
        assert_eq!(tuple(&args(&["a", "b"])), ".{ a, b }");
    }
}
