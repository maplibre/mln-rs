//! A module's C header: an include guard and `extern "C"`, the headers it
//! needs, and its declarations: its constants as `#define`s, each type after
//! the types it names and otherwise in source order, then its functions in
//! source order, with each single-phase object's release after its last
//! constructor. Docs come
//! from the model: an intra-doc link names the C item, `# Errors` becomes
//! `Returns:` and `# Completion errors` `Completes with:`.
//!
//! An object's handle is declared in `base.h`, which every header includes.
//!
//! A type or function that has no C form yet, or a type that names one, is
//! left out, and a comment at the end of the header lists it with the
//! reason. A record that only a stream's items are has no C form at all, as
//! C calls the stream's callback with the record's fields.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    Constant, Doc, ErrorDoc, ErrorKind, Field, Function, Module, Param, Pass, Phases, Prim, Repr, Role, TypeDef,
    TypeKind, TypeRef,
};

use super::text;
use crate::emit::c_abi::{self, CType, Member, Place, Returns, Signature, status};
use crate::emit::text::reflow;

/// The column that lines end by.
const WIDTH: usize = 80;

/// The header of `module`.
///
/// # Errors
///
/// When an item has no C form.
pub(crate) fn module(model: &Model<'_>, module: &Module) -> Result<String, String> {
    let mut header =
        Header { model, module: &module.name, body: String::new(), used: BTreeSet::new(), left_out: Vec::new() };
    for constant in model.api.constants.iter().filter(|constant| constant.module == module.name) {
        header.constant(constant);
    }
    let left_out = left_out_types(model);
    for def in ordered_types(model, &module.name) {
        match left_out.get(&def.id) {
            Some(reason) => header.left_out.push((def.c.name.clone(), reason.clone())),
            None => header.type_def(def)?,
        }
    }
    for item in c_abi::module_functions(model, &module.name) {
        match item {
            c_abi::ModuleFunction::Function(function) => {
                if let Err(error) = header.function(function) {
                    header.left_out.push((format!("{}()", function.c), unprefixed(&function.id, &error)));
                }
            }
            c_abi::ModuleFunction::Release(owner) => header.single_phase_release(owner)?,
        }
    }
    Ok(header.finish(&module.doc))
}

/// The types that have no C form yet, by id, with the reason: those whose
/// declaration fails, and those that name one.
fn left_out_types(model: &Model<'_>) -> BTreeMap<String, String> {
    let mut left_out = BTreeMap::new();
    for module in &model.api.modules {
        let mut scratch =
            Header { model, module: &module.name, body: String::new(), used: BTreeSet::new(), left_out: Vec::new() };
        for def in ordered_types(model, &module.name) {
            let named = dependencies(def).into_iter().find(|id| left_out.contains_key(id));
            let declared = match named {
                Some(id) => Err(format!("names `{id}`, which is left out")),
                None => scratch.type_def(def),
            };
            if let Err(error) = declared {
                left_out.insert(def.id.clone(), unprefixed(&def.id, &error));
            }
        }
    }
    left_out
}

/// The types of `module` that the header declares, each after the types of
/// the module it names.
fn ordered_types<'a>(model: &Model<'a>, module: &str) -> Vec<&'a TypeDef> {
    fn visit<'a>(
        def: &'a TypeDef,
        local: &BTreeMap<&str, &'a TypeDef>,
        seen: &mut BTreeSet<String>,
        ordered: &mut Vec<&'a TypeDef>,
    ) {
        if !seen.insert(def.id.clone()) {
            return;
        }
        for id in dependencies(def) {
            if let Some(dependency) = local.get(id.as_str()) {
                visit(dependency, local, seen, ordered);
            }
        }
        ordered.push(def);
    }
    let local: BTreeMap<&str, &TypeDef> = model
        .api
        .types
        .iter()
        .filter(|def| def.module == module && !matches!(def.kind, TypeKind::Object { .. }))
        .filter(|def| !c_abi::flattened_only(model, def))
        .map(|def| (def.id.as_str(), def))
        .collect();
    let mut ordered = Vec::new();
    let mut seen = BTreeSet::new();
    for def in model.api.types.iter().filter(|def| local.contains_key(def.id.as_str())) {
        visit(def, &local, &mut seen, &mut ordered);
    }
    ordered
}

/// The ids of the types that `def` names.
fn dependencies(def: &TypeDef) -> Vec<String> {
    fn refs(ty: &TypeRef, out: &mut Vec<String>) {
        match ty {
            TypeRef::Ref(id) => out.push(id.clone()),
            TypeRef::List(inner)
            | TypeRef::Optional(inner)
            | TypeRef::Completion(Some(inner))
            | TypeRef::Started(inner) => {
                refs(inner, out);
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    match &def.kind {
        TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
            for field in fields {
                refs(&field.ty, &mut out);
            }
        }
        TypeKind::Registration { callback, fields, .. } => {
            out.push(callback.clone());
            for field in fields {
                refs(&field.ty, &mut out);
            }
        }
        TypeKind::Flags { of, .. } => out.extend(of.iter().cloned()),
        TypeKind::Union { variants, .. } => {
            for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                refs(payload, &mut out);
            }
        }
        TypeKind::Newtype { inner } => refs(inner, &mut out),
        TypeKind::Callback { params, returns, .. } => {
            for param in params {
                refs(&param.ty, &mut out);
            }
            if let Some(returns) = returns {
                refs(returns, &mut out);
            }
        }
        TypeKind::Object { .. } | TypeKind::Enum { .. } => {}
    }
    out
}

struct Header<'a> {
    model: &'a Model<'a>,
    module: &'a str,
    body: String,
    /// The C types that the declarations name.
    used: BTreeSet<String>,
    /// The types and functions left out, by C name, with the reason.
    left_out: Vec<(String, String)>,
}

/// `error` without the prefix of the function `id` that it concerns.
fn unprefixed(id: &str, error: &str) -> String {
    error.strip_prefix(&format!("`{id}`: ")).unwrap_or(error).to_owned()
}

/// A name of the model's C projection that a kind has.
fn c_name<'a>(name: Option<&'a String>, def: &TypeDef, what: &str) -> Result<&'a str, String> {
    name.map(String::as_str).ok_or_else(|| format!("`{}` has no C {what}", def.id))
}

/// The function that releases a handle of `ty`, when `ty` is an object.
fn release_of(model: &Model<'_>, ty: &TypeRef) -> Result<Option<String>, String> {
    let TypeRef::Ref(id) = ty else { return Ok(None) };
    let object = model.ty(id)?;
    Ok(match object.kind {
        TypeKind::Object { phases: Phases::One } => {
            Some(c_name(object.c.release.as_ref(), object, "release")?.to_owned())
        }
        TypeKind::Object { phases: Phases::Two } => Some(format!("{}_dispose", object.c.name)),
        _ => None,
    })
}

impl Header<'_> {
    /// `#define NAME value`, with the suffix of the value's C type.
    fn constant(&mut self, constant: &Constant) {
        let suffix = match constant.ty {
            Prim::U64 => "ull",
            Prim::U8 | Prim::U16 | Prim::U32 | Prim::Usize => "u",
            _ => "",
        };
        self.doc(&constant.doc, "");
        let _ = writeln!(self.body, "#define {} {}{suffix}\n", constant.c, constant.value);
    }

    fn type_def(&mut self, def: &TypeDef) -> Result<(), String> {
        self.type_body(def)?;
        if let Some(list) = &def.c.list {
            let members = c_abi::list_members(self.model, def)?;
            let summary = format!("A list of {} that the library lends.", def.c.name);
            let body = format!(
                "Step through `items` by `item_size` bytes, as MLN_STRIDED_AT() does: a newer library's items can be \
                 larger than the {} in these headers.",
                def.c.name
            );
            self.doc(&Doc { summary, body, ..Doc::default() }, "");
            self.aggregate("struct", list, &members, &[]);
        }
        Ok(())
    }

    fn type_body(&mut self, def: &TypeDef) -> Result<(), String> {
        let name = def.c.name.as_str();
        match &def.kind {
            TypeKind::Object { .. } => {}
            TypeKind::Enum { values, .. } => {
                let constants = values
                    .iter()
                    .map(|value| (&value.doc, format!("{} = {}", value.c, value.value)))
                    .collect::<Vec<_>>();
                self.doc(&def.doc, "");
                self.enumeration(name, "uint32_t", &constants);
            }
            TypeKind::Flags { of, offset, repr, bits: own, constants } => {
                let bits = def.c.bits.as_ref().ok_or_else(|| format!("`{}` has no C bits", def.id))?;
                let flag = |value: &str| {
                    bits.get(value).map(ToOwned::to_owned).ok_or_else(|| format!("`{}.{value}` has no bit", def.id))
                };
                let (int, one) = match repr {
                    Repr::U32 => ("uint32_t", "1U"),
                    Repr::U64 => ("uint64_t", "1ULL"),
                };
                let mut items: Vec<(&Doc, String)> = Vec::new();
                let summary = if let Some(of) = of {
                    let of_def = self.model.ty(of)?;
                    let TypeKind::Enum { values, .. } = &of_def.kind else {
                        return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
                    };
                    let bit = |value: &str| match offset {
                        0 => format!("{one} << {value}"),
                        offset => format!("{one} << ({value} - {offset}U)"),
                    };
                    // A value below the offset has no bit.
                    for value in values.iter().filter(|value| value.value >= *offset) {
                        items.push((&value.doc, format!("{} = {}", flag(&value.name)?, bit(&value.c))));
                    }
                    format!("A bit of {name}: one {}.", of_def.c.name)
                } else {
                    for bit in own {
                        items.push((&bit.doc, format!("{} = {one} << {}", flag(&bit.name)?, bit.bit)));
                    }
                    format!("A bit of {name}.")
                };
                for constant in constants {
                    let terms = constant.values.iter().map(|value| flag(value)).collect::<Result<Vec<_>, _>>()?;
                    items.push((&constant.doc, format!("{} = {}", constant.c, terms.join(" | "))));
                }
                let flag_type = c_name(def.c.flag.as_ref(), def, "bit enum")?;
                self.doc(&Doc { summary, ..Doc::default() }, "");
                self.enumeration(flag_type, int, &items);
                self.doc(&def.doc, "");
                let _ = writeln!(self.body, "typedef {int} {name};\n");
            }
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                self.mask(def, fields)?;
                let members = c_abi::record_members(self.model, def)?;
                self.doc(&def.doc, "");
                self.structure(name, &members, fields)?;
            }
            TypeKind::Union { variants, .. } => {
                let kinds = variants
                    .iter()
                    .map(|variant| (&variant.doc, format!("{} = {}", variant.c, variant.value)))
                    .collect::<Vec<_>>();
                let kind = c_name(def.c.kind.as_ref(), def, "kind enum")?;
                let summary = format!("The kind of a {name}.");
                self.doc(&Doc { summary, ..Doc::default() }, "");
                self.enumeration(kind, "uint32_t", &kinds);
                let (data, members) = c_abi::union_members(self.model, def)?;
                if let Some(data_name) = &def.c.data {
                    let summary = format!("The data of a {name}, which its kind selects.");
                    self.doc(&Doc { summary, ..Doc::default() }, "");
                    self.aggregate("union", data_name, &data, &[]);
                }
                self.doc(&def.doc, "");
                self.aggregate("struct", name, &members, &[]);
            }
            TypeKind::Newtype { inner } => {
                let inner = c_abi::value(self.model, inner, Place::Field)?;
                self.doc(&def.doc, "");
                let _ = writeln!(self.body, "typedef {};\n", inner.declare(name));
            }
            TypeKind::Callback { params, returns, synchronous, .. } => {
                let out = c_abi::callback_out(self.model, def)?;
                if let Some(out) = out.as_ref().filter(|out| out.name == "out_response") {
                    self.response(def, &out.name)?;
                }
                // An optional value that C passes as a pointer points to the
                // library's memory, as a lent view does, and so does the
                // place for a synchronous callback's result.
                let mut pointed = Vec::new();
                for param in params {
                    pointed.push(match &param.ty {
                        TypeRef::Optional(inner) => !c_abi::holds_none(self.model, inner)?,
                        _ => false,
                    });
                }
                let mut all = params.clone();
                if let Some(out) = &out {
                    pointed.push(true);
                    all.push(Param {
                        name: out.name.clone(),
                        ty: TypeRef::Prim(Prim::Bool),
                        pass: Pass::Lent,
                        c_count: None,
                    });
                }
                let mut lifetimes: Vec<String> =
                    lent_where(&all, |index, param| param.pass == Pass::Lent || pointed[index])
                        .map(|(names, several)| {
                            let verb = if several { "stay" } else { "stays" };
                            format!("{names} {verb} valid until the callback returns.")
                        })
                        .into_iter()
                        .collect();
                // A struct given by value lends what it points to.
                let holding = lent_where(params, |index, param| {
                    param.pass != Pass::Lent && !pointed[index] && c_abi::holds_memory(self.model, &param.ty)
                });
                if let Some((names, several)) = holding {
                    let verb = if several { "point" } else { "points" };
                    lifetimes.push(format!("What {names} {verb} to stays valid until the callback returns."));
                }
                // An object given by value is the host's, until it releases it.
                for param in params.iter().filter(|param| param.pass == Pass::Owned) {
                    if let Some(release) = release_of(self.model, &param.ty)? {
                        lifetimes.push(format!(
                            "`{}` is a new handle, which the callback owns and releases with {release}().",
                            param.name
                        ));
                    }
                }
                let mut params = c_abi::callback_params(self.model, params)?;
                params.extend(out.clone());
                let mut doc = def.doc.clone();
                let returns = if *synchronous {
                    let failure = match (&out, returns) {
                        (Some(out), Some(returns)) => format!(
                            "On a status other than MLN_STATUS_OK, the library ignores `{}`: {}.",
                            out.name,
                            default_answer(returns)
                        ),
                        _ => "The library waits for the callback to return.".to_owned(),
                    };
                    doc.body = if doc.body.is_empty() { failure } else { format!("{}\n\n{failure}", doc.body) };
                    "mln_status".to_owned()
                } else {
                    "void".to_owned()
                };
                self.doc_with(&doc, &[], &[], &lifetimes, "");
                let params = self.declare_all(&params);
                let declaration = call_like(&format!("typedef {returns} (*{name})"), &params, ";");
                let _ = writeln!(self.body, "{declaration}\n");
            }
            TypeKind::Registration { callback, optional_callback, fields, .. } => {
                let TypeKind::Callback { synchronous, .. } = self.model.ty(callback)?.kind else {
                    return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
                };
                let members = c_abi::registration_members(self.model, callback, synchronous, fields)?;
                let rules = c_abi::rules_fields(self.model, callback)?;
                let mut doc = def.doc.clone();
                if !rules.is_empty() {
                    let callback = &self.model.ty(callback)?.c.name;
                    let note = format!(
                        "Set `callback`, or leave it null and set the rules that follow `release_user_data`, which \
                         stand in for a {callback} and carry no user data. A registration with a callback ignores the \
                         rules."
                    );
                    doc.body = if doc.body.is_empty() { note } else { format!("{}\n\n{note}", doc.body) };
                }
                if *optional_callback {
                    let carries = if synchronous { "user data" } else { "user data or queue" };
                    let note = format!("Leave `callback` null for none, which carries no {carries}.");
                    doc.body = if doc.body.is_empty() { note } else { format!("{}\n\n{note}", doc.body) };
                }
                self.doc(&doc, "");
                let fields: Vec<Field> = rules.into_iter().chain(fields.iter().cloned()).collect();
                self.structure(name, &members, &fields)?;
            }
        }
        Ok(())
    }

    /// The presence mask of a record or options type whose `fields` have
    /// bits: its bit enum and its set.
    fn mask(&mut self, def: &TypeDef, fields: &[Field]) -> Result<(), String> {
        let bits: Vec<(&Field, u32)> =
            fields.iter().filter_map(|field| field.bit.get().map(|bit| (field, bit))).collect();
        if bits.is_empty() {
            return Ok(());
        }
        let mut constants = Vec::new();
        for (field, bit) in &bits {
            let constant = field.c.as_ref().and_then(|c| c.bit.as_ref());
            let constant = constant.ok_or_else(|| format!("`{}.{}` has no C bit", def.id, field.name))?;
            constants.push((&field.doc, format!("{constant} = 1U << {bit}")));
        }
        let field_type = c_name(def.c.field.as_ref(), def, "mask bit enum")?;
        let fields_type = c_name(def.c.fields.as_ref(), def, "mask")?;
        let summary = format!("The fields that {} sets.", def.c.name);
        self.doc(&Doc { summary, ..Doc::default() }, "");
        self.enumeration(field_type, "uint32_t", &constants);
        let summary = format!("A set of {field_type} bits.");
        self.doc(&Doc { summary, ..Doc::default() }, "");
        let _ = writeln!(self.body, "typedef uint32_t {fields_type};\n");
        Ok(())
    }

    fn function(&mut self, function: &Function) -> Result<(), String> {
        if let Some(error) = super::rust::unexported(self.model, function) {
            return Err(error);
        }
        let signature = c_abi::signature(self.model, function)?;
        let mut lifetimes = Vec::new();
        if let Some((names, _)) = lent(&function.params) {
            lifetimes.push(format!("The library uses {names} only until the function returns."));
        }
        if let Some(names) = consumed(self.model, function)? {
            lifetimes.push(format!("The function retires {names} whatever it returns."));
        }
        if let Some(word) = c_abi::returned_text(function) {
            lifetimes.push(c_abi::returned_text_lifetimes(word));
        }
        if let Some(TypeRef::Completion(Some(ty))) = &function.result {
            let value = c_abi::completion_value(self.model, ty)?;
            self.note(&value.item);
            let item = value.item.c();
            let (points, verb) = match value.count {
                c_abi::ValueCount::One => (format!("one `{item}`"), "stays"),
                c_abi::ValueCount::Optional => (format!("one `{item}`, or none with a `value_count` of 0"), "stays"),
                c_abi::ValueCount::List => {
                    (format!("`value_count` `{item}` items, each `value_size` bytes apart"), "stay")
                }
            };
            let item_type = match &**ty {
                TypeRef::Optional(item) | TypeRef::List(item) => &**item,
                ty => ty,
            };
            let lent = match (c_abi::holds_memory(self.model, item_type), verb) {
                (false, _) => "",
                (true, "stay") => ", with what they point to,",
                (true, _) => ", with what it points to,",
            };
            lifetimes.push(format!(
                "On success, the completion result's `value` points to {points}, which {verb} valid{lent} until the \
                 callback returns."
            ));
        }
        if let Some(TypeRef::Started(_)) = &function.result {
            let word = c_abi::result_word(self.model, function)?;
            lifetimes.push(format!(
                "On success, `out_{word}` holds the new handle when the function returns, and the completion runs \
                 once the object is ready."
            ));
        }
        // A constructor's handle is plainly the caller's; any other function's
        // object result is a new handle too, not one that the library keeps.
        if function.role != Role::Constructor
            && let Some(result) = &function.result
        {
            let (object, optional) = match result {
                TypeRef::Optional(inner) => (&**inner, true),
                ty => (ty, false),
            };
            if let Some(release) = release_of(self.model, object)? {
                let word = c_abi::result_word(self.model, function)?;
                let unless = if optional { ", unless 0 for none," } else { "" };
                lifetimes.push(format!(
                    "On success, `out_{word}`{unless} is a new handle, which the caller releases with {release}()."
                ));
            }
        }
        if c_abi::completion_nullable(function) {
            lifetimes.push("`completion` may be null when the caller doesn't need the result.".to_owned());
        }
        if c_abi::lent_result(self.model, function) {
            lifetimes.push(c_abi::lent_result_lifetimes(self.model, function)?);
        }
        lifetimes.extend(c_abi::receiver_lifetimes(self.model, function)?);
        if let Some(len) = &function.result_len {
            let word = c_abi::result_word(self.model, function)?;
            let count = function
                .params
                .iter()
                .find(|param| param.name == *len)
                .and_then(|param| param.c_count.as_deref())
                .ok_or_else(|| format!("`{}`: `{len}` has no C count", function.id))?;
            lifetimes.push(format!("The function writes `{count}` items to `out_{word}`, one for each of `{len}`."));
        }
        self.doc_with(&function.doc, &function.errors, &function.completion_errors, &lifetimes, "");
        self.declare_function(&function.c, &signature);
        Ok(())
    }

    /// The answer that synchronous callback `def` fills through `out`, and
    /// the function that adds an item of its list result, or sets its
    /// result.
    fn response(&mut self, def: &TypeDef, out: &str) -> Result<(), String> {
        let response = c_abi::response(def);
        let (function, signature, answering) = c_abi::response_function(self.model, def)?;
        let summary = format!("The answer that a {} fills with {function}().", def.c.name);
        let body = "The library makes each one, for one call of the callback.".to_owned();
        self.doc(&Doc { summary, body, ..Doc::default() }, "");
        let declaration = format!("typedef struct {response} {response};");
        let declaration = if declaration.len() <= WIDTH {
            declaration
        } else {
            format!("typedef struct {response}\n  {response};")
        };
        let _ = writeln!(self.body, "{declaration}\n");
        let summary = match answering {
            c_abi::Answering::Push => {
                format!("Adds a copy of `item` to the answer of the {} that received `{out}`.", def.c.name)
            }
            c_abi::Answering::Set => format!(
                "Answers the {} that received `{out}` with a copy of `value`, in place of an earlier answer.",
                def.c.name
            ),
        };
        let returns =
            vec![ErrorDoc { kind: ErrorKind::InvalidState, doc: "when that callback has returned.".to_owned() }];
        self.doc_with(&Doc { summary, ..Doc::default() }, &returns, &[], &[], "");
        self.declare_function(&function, &signature);
        Ok(())
    }

    fn single_phase_release(&mut self, owner: &TypeDef) -> Result<(), String> {
        let summary = format!("Releases a {}.", owner.c.name);
        let release = c_name(owner.c.release.as_ref(), owner, "release")?;
        self.doc(&Doc { summary, ..Doc::default() }, "");
        self.declare_function(release, &c_abi::single_phase_release(owner)?);
        Ok(())
    }

    fn declare_function(&mut self, name: &str, signature: &Signature) {
        let returns = match &signature.returns {
            Returns::Status => "mln_status".to_owned(),
            Returns::Void => "void".to_owned(),
            Returns::Value(ty) => {
                self.note(ty);
                ty.c()
            }
        };
        let params = self.declare_all(&signature.params);
        let params = if params.is_empty() { vec!["void".to_owned()] } else { params };
        let declaration = function_like(&returns, name, &params);
        let _ = writeln!(self.body, "{declaration}\n");
    }

    /// Each member's declaration, noting the types it names.
    fn declare_all(&mut self, members: &[Member]) -> Vec<String> {
        members
            .iter()
            .map(|member| {
                self.note(&member.ty);
                member.ty.declare(&member.name)
            })
            .collect()
    }

    fn note(&mut self, ty: &CType) {
        match ty {
            CType::Scalar(c, _) => {
                self.used.insert((*c).to_owned());
            }
            CType::Named(name) => {
                self.used.insert(name.clone());
            }
            CType::Pointer { to, .. } | CType::Array { of: to, .. } => self.note(to),
            CType::Void => {}
        }
    }

    /// `typedef enum name : int { .. } name;`, of the integer `int`.
    fn enumeration(&mut self, name: &str, int: &str, constants: &[(&Doc, String)]) {
        let _ = writeln!(self.body, "typedef enum {name} : {int} {{");
        for (doc, constant) in constants {
            self.doc(doc, "  ");
            let _ = writeln!(self.body, "{},", wrap_constant(constant));
        }
        let _ = writeln!(self.body, "}} {name};\n");
    }

    /// A struct whose last members are those of `fields`, each field's doc
    /// on its first member.
    fn structure(&mut self, name: &str, members: &[Member], fields: &[Field]) -> Result<(), String> {
        // A registration that a field points to is none when null.
        let mut owned = Vec::new();
        for field in fields {
            let mut doc = field.doc.clone();
            if let TypeRef::Optional(inner) = &field.ty
                && let TypeRef::Ref(id) = &**inner
                && let TypeKind::Registration { .. } = self.model.ty(id)?.kind
            {
                let note = "Null for none.";
                doc.body = if doc.body.is_empty() { note.to_owned() } else { format!("{}\n\n{note}", doc.body) };
            }
            owned.push(doc);
        }
        let mut docs = Vec::new();
        for (field, doc) in fields.iter().zip(&owned) {
            let count = c_abi::field_members(self.model, field)?.len();
            docs.push(Some(doc));
            docs.extend(core::iter::repeat_n(None, count - 1));
        }
        let mut all_docs = vec![None; members.len() - docs.len()];
        all_docs.extend(docs);
        self.aggregate("struct", name, members, &all_docs);
        Ok(())
    }

    fn aggregate(&mut self, keyword: &str, name: &str, members: &[Member], docs: &[Option<&Doc>]) {
        let _ = writeln!(self.body, "typedef {keyword} {name} {{");
        for (index, member) in members.iter().enumerate() {
            if let Some(Some(doc)) = docs.get(index) {
                self.doc(doc, "  ");
            }
            self.note(&member.ty);
            let _ = writeln!(self.body, "  {};", member.ty.declare(&member.name));
        }
        let _ = writeln!(self.body, "}} {name};\n");
    }

    /// A doc comment at `indent`: the summary and the body. An empty doc
    /// writes nothing.
    fn doc(&mut self, doc: &Doc, indent: &str) {
        self.doc_with(doc, &[], &[], &[], indent);
    }

    /// A doc comment at `indent`: the summary, the body, and the sections in
    /// their order, with the paragraphs `lifetimes` last. An empty doc
    /// writes nothing.
    fn doc_with(
        &mut self,
        doc: &Doc,
        errors: &[ErrorDoc],
        completion_errors: &[ErrorDoc],
        lifetimes: &[String],
        indent: &str,
    ) {
        let paragraphs = self.doc_paragraphs(doc, errors, completion_errors, lifetimes, WIDTH - indent.len() - 3);
        // Text that opens or closes a block comment, as a URL glob does, goes
        // in line comments instead, which a `/*` or `*/` can't end or nest in.
        if paragraphs.iter().flatten().any(|line| line.contains("/*") || line.contains("*/")) {
            let paragraphs = self.doc_paragraphs(doc, errors, completion_errors, lifetimes, WIDTH - indent.len() - 4);
            for (index, paragraph) in paragraphs.iter().enumerate() {
                if index > 0 {
                    let _ = writeln!(self.body, "{indent}///");
                }
                for line in paragraph {
                    if line.is_empty() {
                        let _ = writeln!(self.body, "{indent}///");
                    } else {
                        let _ = writeln!(self.body, "{indent}/// {line}");
                    }
                }
            }
            return;
        }
        match paragraphs.as_slice() {
            [] => {}
            [paragraph] if paragraph.len() == 1 && indent.len() + paragraph[0].len() + 7 <= WIDTH => {
                let _ = writeln!(self.body, "{indent}/** {} */", paragraph[0]);
            }
            paragraphs => {
                let _ = writeln!(self.body, "{indent}/**");
                for (index, paragraph) in paragraphs.iter().enumerate() {
                    if index > 0 {
                        let _ = writeln!(self.body, "{indent} *");
                    }
                    for line in paragraph {
                        if line.is_empty() {
                            let _ = writeln!(self.body, "{indent} *");
                        } else {
                            let _ = writeln!(self.body, "{indent} * {line}");
                        }
                    }
                }
                let _ = writeln!(self.body, "{indent} */");
            }
        }
    }

    /// A doc comment's paragraphs, each a list of lines at most `width` wide:
    /// the summary, the body, and the sections in their order, with the
    /// paragraphs `lifetimes` last.
    fn doc_paragraphs(
        &self,
        doc: &Doc,
        errors: &[ErrorDoc],
        completion_errors: &[ErrorDoc],
        lifetimes: &[String],
        width: usize,
    ) -> Vec<Vec<String>> {
        let mut paragraphs = Vec::new();
        for part in [&doc.summary, &doc.body] {
            paragraphs.extend(reflow(&text(self.model, part), width));
        }
        let mut section = |title: &str, content: &str| {
            let mut lines = vec![format!("{title}:")];
            for (index, paragraph) in reflow(content, width).into_iter().enumerate() {
                if index > 0 {
                    lines.push(String::new());
                }
                lines.extend(paragraph);
            }
            paragraphs.push(lines);
        };
        if let Some(threads) = &doc.sections.threads {
            section("Threads", &text(self.model, threads));
        }
        if let Some(web) = &doc.sections.web {
            section("Web", &text(self.model, web));
        }
        let bullets = |errors: &[ErrorDoc]| {
            let lines: Vec<String> = errors
                .iter()
                .map(|error| format!("- {} {}", status(error.kind), text(self.model, &error.doc)))
                .collect();
            lines.join("\n")
        };
        if !errors.is_empty() {
            section("Returns", &bullets(errors));
        }
        if !completion_errors.is_empty() {
            section("Completes with", &bullets(completion_errors));
        }
        if !lifetimes.is_empty() {
            section("Lifetimes", &lifetimes.join("\n\n"));
        }
        paragraphs
    }

    /// The header: its file comment, guard, includes and declarations.
    fn finish(self, doc: &Doc) -> String {
        let guard = format!("MAPLIBRE_NATIVE_C_{}_H", self.module.to_uppercase());
        let mut out = String::new();
        let _ = writeln!(out, "/**\n * @file maplibre_native_c/{}.h", self.module);
        for paragraph in reflow(&text(self.model, &doc.summary), WIDTH - 3) {
            for line in paragraph {
                let _ = writeln!(out, " * {line}");
            }
        }
        let _ = writeln!(out, " */\n\n#ifndef {guard}\n#define {guard}\n");
        let mut system = Vec::new();
        if self.used.contains("bool") {
            system.push("stdbool.h");
        }
        if self.used.contains("size_t") {
            system.push("stddef.h");
        }
        system.push("stdint.h");
        for header in system {
            let _ = writeln!(out, "#include <{header}>");
        }
        let _ = writeln!(out);
        for header in self.includes() {
            let _ = writeln!(out, "#include \"{header}\"");
        }
        let _ = writeln!(out, "\n#ifdef __cplusplus\nextern \"C\" {{\n#endif\n");
        out.push_str(&self.body);
        if !self.left_out.is_empty() {
            let _ = writeln!(out, "/*\n * Left out, with no C form yet:");
            for (name, reason) in &self.left_out {
                for (index, line) in reflow(&format!("{name}: {reason}"), WIDTH - 5).concat().iter().enumerate() {
                    let bullet = if index == 0 { "-" } else { " " };
                    let _ = writeln!(out, " * {bullet} {line}");
                }
            }
            let _ = writeln!(out, " */\n");
        }
        let _ = writeln!(out, "#ifdef __cplusplus\n}}\n#endif\n\n#endif  // {guard}");
        out
    }

    /// The headers of the library that the declarations need: `base.h`, and
    /// the ones that declare the types they name.
    fn includes(&self) -> Vec<String> {
        let mut modules: BTreeMap<String, &str> = BTreeMap::new();
        for def in &self.model.api.types {
            // Handles are base.h's.
            if matches!(def.kind, TypeKind::Object { .. }) {
                continue;
            }
            let names = [&def.c.flag, &def.c.kind, &def.c.data, &def.c.field, &def.c.fields];
            for name in core::iter::once(&def.c.name).chain(names.into_iter().flatten()) {
                modules.insert(name.clone(), def.module.as_str());
            }
        }
        // The vocabulary's types that other headers declare.
        modules.insert("mln_web_object".to_owned(), "web");
        modules.insert("mln_wake".to_owned(), "wake");
        let mut includes = vec!["base.h".to_owned()];
        if self.used.contains("mln_completion") {
            includes.push("completion.h".to_owned());
        }
        let others: BTreeSet<&str> = self
            .used
            .iter()
            .filter_map(|name| modules.get(name).copied())
            .filter(|module| *module != self.module)
            .collect();
        includes.extend(others.into_iter().map(|module| format!("{module}.h")));
        includes
    }
}

/// The lent parameters among `params`, as a list of their names in code
/// spans, and whether there are several, or `None` when none is lent.
fn lent(params: &[Param]) -> Option<(String, bool)> {
    lent_where(params, |_, param| param.pass == Pass::Lent)
}

/// The handles that `function` retires, its receiver's and its consumed
/// parameters', as a list of their names in code spans, or `None` when it
/// retires none.
fn consumed(model: &Model<'_>, function: &Function) -> Result<Option<String>, String> {
    let mut names = Vec::new();
    if function.consumes
        && let Some(owner) = &function.owner
    {
        names.push(format!("`{}`", c_abi::receiver(model.ty(owner)?)?));
    }
    names.extend(
        function.params.iter().filter(|param| param.pass == Pass::Consumed).map(|param| format!("`{}`", param.name)),
    );
    let Some((last, others)) = names.split_last() else { return Ok(None) };
    Ok(Some(if others.is_empty() { last.clone() } else { format!("{} and {last}", others.join(", ")) }))
}

/// The names of the `params` that `lends` picks, as [`lent`] lists them.
fn lent_where(params: &[Param], lends: impl Fn(usize, &Param) -> bool) -> Option<(String, bool)> {
    let names: Vec<String> = params
        .iter()
        .enumerate()
        .filter(|(index, param)| lends(*index, param))
        .map(|(_, param)| format!("`{}`", param.name))
        .collect();
    let (last, others) = names.split_last()?;
    let list = if others.is_empty() { last.clone() } else { format!("{} and {last}", others.join(", ")) };
    Some((list, !others.is_empty()))
}

/// The answer that a synchronous callback's result of `ty` defaults to,
/// in words.
fn default_answer(ty: &TypeRef) -> &'static str {
    match ty {
        TypeRef::Prim(Prim::Bool) => "the answer is false",
        TypeRef::Prim(_) => "the answer is zero",
        TypeRef::List(_) => "the answer has no items",
        _ => "the answer is the result's default",
    }
}

/// `prefix(params)suffix` on one line when it fits, and otherwise with the
/// parameters on lines of their own, indented, as many to a line as fit.
fn call_like(prefix: &str, params: &[String], suffix: &str) -> String {
    let one_line = format!("{prefix}({}){suffix}", params.join(", "));
    if one_line.len() <= WIDTH {
        return one_line;
    }
    let mut lines = Vec::new();
    let mut line = String::from("  ");
    for (index, param) in params.iter().enumerate() {
        let piece = if index + 1 < params.len() { format!("{param},") } else { param.clone() };
        if line.len() > 2 && line.len() + 1 + piece.len() > WIDTH {
            lines.push(core::mem::replace(&mut line, String::from("  ")));
        }
        if line.len() > 2 {
            line.push(' ');
        }
        line.push_str(&piece);
    }
    lines.push(line);
    format!("{prefix}(\n{}\n){suffix}", lines.join("\n"))
}

/// A function's declaration, `MLN_API returns name(params) MLN_NOEXCEPT;`,
/// laid out as clang-format lays out the handwritten headers: on one line
/// when it fits, and otherwise with a break after a return type other than
/// `void` when the rest then fits on a line, or as [`call_like`] has it.
fn function_like(returns: &str, name: &str, params: &[String]) -> String {
    let suffix = " MLN_NOEXCEPT;";
    let one_line = format!("MLN_API {returns} {name}({}){suffix}", params.join(", "));
    if one_line.len() <= WIDTH {
        return one_line;
    }
    let rest = format!("{name}({}){suffix}", params.join(", "));
    if returns != "void" && rest.len() <= WIDTH {
        return format!("MLN_API {returns}\n{rest}");
    }
    call_like(&format!("MLN_API {returns} {name}"), params, suffix)
}

/// An enum constant's line, `  NAME = value`, without its comma, wrapped as
/// clang-format wraps it when it would pass the width: a shift breaks before
/// its `<<`, and a set of `|` terms after each `|` that ends a full line,
/// starting on a line of its own when its first term doesn't fit after the
/// `=`.
fn wrap_constant(constant: &str) -> String {
    let line = format!("  {constant}");
    // The comma that follows.
    if line.len() < WIDTH {
        return line;
    }
    let Some((name, value)) = line.split_once(" = ") else { return line };
    if let Some((left, right)) = value.split_once(" << ") {
        return format!("{name} = {left}\n    << {right}");
    }
    let terms: Vec<&str> = value.split(" | ").collect();
    let mut lines: Vec<String> = Vec::new();
    let mut current = format!("{name} = {}", terms[0]);
    if current.len() + 2 > WIDTH {
        lines.push(format!("{name} ="));
        current = format!("      {}", terms[0]);
    }
    for (index, term) in terms.iter().enumerate().skip(1) {
        // ` |` ends a line, and `,` the last.
        let end = if index + 1 == terms.len() { 1 } else { 2 };
        if current.len() + 3 + term.len() + end > WIDTH {
            lines.push(format!("{current} |"));
            current = format!("    {term}");
        } else {
            current = format!("{current} | {term}");
        }
    }
    lines.push(current);
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_declarations_wrap_their_parameters() {
        let short = call_like("MLN_API mln_status mln_a", &["int x".to_owned()], " MLN_NOEXCEPT;");
        assert_eq!(short, "MLN_API mln_status mln_a(int x) MLN_NOEXCEPT;");
        let params: Vec<String> = [
            "void* user_data",
            "mln_log_severity severity",
            "mln_log_event event",
            "int64_t code",
            "mln_buffer_view message",
        ]
        .map(ToOwned::to_owned)
        .to_vec();
        assert_eq!(
            call_like("typedef void (*mln_log_callback)", &params, ";"),
            "typedef void (*mln_log_callback)(\n  void* user_data, mln_log_severity severity, mln_log_event event, int64_t code,\n  mln_buffer_view message\n);"
        );
    }

    #[test]
    fn long_constants_wrap_as_clang_format_wraps_them() {
        let cases = [
            (
                "MLN_LOG_SEVERITY_FLAG_ALL = MLN_LOG_SEVERITY_FLAG_INFO | MLN_LOG_SEVERITY_FLAG_WARNING | MLN_LOG_SEVERITY_FLAG_ERROR",
                "  MLN_LOG_SEVERITY_FLAG_ALL = MLN_LOG_SEVERITY_FLAG_INFO |\n    MLN_LOG_SEVERITY_FLAG_WARNING | MLN_LOG_SEVERITY_FLAG_ERROR",
            ),
            (
                "MLN_RUNTIME_EVENT_FLAG_ALL_MAP_EVENTS = MLN_RUNTIME_EVENT_FLAG_MAP_CAMERA_WILL_CHANGE | MLN_RUNTIME_EVENT_FLAG_MAP_IDLE",
                "  MLN_RUNTIME_EVENT_FLAG_ALL_MAP_EVENTS =\n      MLN_RUNTIME_EVENT_FLAG_MAP_CAMERA_WILL_CHANGE |\n    MLN_RUNTIME_EVENT_FLAG_MAP_IDLE",
            ),
            (
                "MLN_RUNTIME_EVENT_FLAG_MAP_CAMERA_WILL_CHANGE = 1U << MLN_RUNTIME_EVENT_TYPE_MAP_CAMERA_WILL_CHANGE",
                "  MLN_RUNTIME_EVENT_FLAG_MAP_CAMERA_WILL_CHANGE = 1U\n    << MLN_RUNTIME_EVENT_TYPE_MAP_CAMERA_WILL_CHANGE",
            ),
        ];
        for (constant, wrapped) in cases {
            assert_eq!(wrap_constant(constant), wrapped);
        }
    }

    #[test]
    fn long_functions_break_after_a_return_type_when_the_rest_fits() {
        let params = ["mln_diagnostic* out_diagnostic".to_owned()];
        assert_eq!(
            function_like("mln_status", "mln_log_clear_callback", &params),
            "MLN_API mln_status\nmln_log_clear_callback(mln_diagnostic* out_diagnostic) MLN_NOEXCEPT;"
        );
        let params = ["mln_registry_builder builder".to_owned()];
        assert_eq!(
            function_like("void", "mln_registry_builder_release_with_a_longer_name", &params),
            "MLN_API void mln_registry_builder_release_with_a_longer_name(\n  mln_registry_builder builder\n) MLN_NOEXCEPT;"
        );
    }
}
