//! A module's C header: an include guard and `extern "C"`, the headers it
//! needs, and its declarations: its constants as `#define`s, each type after
//! the types it names and otherwise in source order, then its functions in
//! source order, with each single-phase object's release after its last
//! constructor. Docs come
//! from the model: an intra-doc link names the C item, `# Errors` becomes
//! `Returns:` and `# Completion errors` `Completes with:`.
//!
//! An object's handle is declared in `base.h`, which every header includes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mln_ffi_model::index::Index as Model;
use mln_ffi_model::schema::{
    Constant, Doc, ErrorDoc, Field, Function, Module, Param, Pass, Prim, TypeDef, TypeKind, TypeRef,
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
    let mut header = Header { model, module: &module.name, body: String::new(), used: BTreeSet::new() };
    for constant in model.api.constants.iter().filter(|constant| constant.module == module.name) {
        header.constant(constant);
    }
    for def in ordered_types(model, &module.name) {
        header.type_def(def)?;
    }
    for item in c_abi::module_functions(model, &module.name) {
        match item {
            c_abi::ModuleFunction::Function(function) => header.function(function)?,
            c_abi::ModuleFunction::Release(owner) => header.single_phase_release(owner)?,
        }
    }
    Ok(header.finish(&module.doc))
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
            TypeRef::List(inner) | TypeRef::Optional(inner) | TypeRef::Completion(Some(inner)) => refs(inner, out),
            _ => {}
        }
    }
    let mut out = Vec::new();
    match &def.kind {
        TypeKind::Record { fields, .. } | TypeKind::Options { fields } => {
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
        TypeKind::Flags { of, .. } => out.push(of.clone()),
        TypeKind::Union { variants, .. } => {
            for variant in variants {
                refs(&variant.payload, &mut out);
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
}

/// A name of the model's C projection that a kind has.
fn c_name<'a>(name: Option<&'a String>, def: &TypeDef, what: &str) -> Result<&'a str, String> {
    name.map(String::as_str).ok_or_else(|| format!("`{}` has no C {what}", def.id))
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
        let name = def.c.name.as_str();
        match &def.kind {
            TypeKind::Object { .. } => {}
            TypeKind::Enum { values, .. } => {
                let constants = values
                    .iter()
                    .map(|value| (&value.doc, format!("{} = {}", value.c, value.value)))
                    .collect::<Vec<_>>();
                self.doc(&def.doc, "");
                self.enumeration(name, &constants);
            }
            TypeKind::Flags { of, offset, constants } => {
                let of_def = self.model.ty(of)?;
                let TypeKind::Enum { values, .. } = &of_def.kind else {
                    return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
                };
                let bits = def.c.bits.as_ref().ok_or_else(|| format!("`{}` has no C bits", def.id))?;
                let flag = |value: &str| {
                    bits.get(value).map(ToOwned::to_owned).ok_or_else(|| format!("`{of}.{value}` has no bit"))
                };
                let bit = |value: &str| match offset {
                    0 => format!("1U << {value}"),
                    offset => format!("1U << ({value} - {offset}U)"),
                };
                // A value below the offset has no bit.
                let mut items: Vec<(&Doc, String)> = Vec::new();
                for value in values.iter().filter(|value| value.value >= *offset) {
                    items.push((&value.doc, format!("{} = {}", flag(&value.name)?, bit(&value.c))));
                }
                for constant in constants {
                    let terms = constant.values.iter().map(|value| flag(value)).collect::<Result<Vec<_>, _>>()?;
                    items.push((&constant.doc, format!("{} = {}", constant.c, terms.join(" | "))));
                }
                let flag_type = c_name(def.c.flag.as_ref(), def, "bit enum")?;
                let summary = format!("A bit of {name}: one {}.", of_def.c.name);
                self.doc(&Doc { summary, ..Doc::default() }, "");
                self.enumeration(flag_type, &items);
                self.doc(&def.doc, "");
                let _ = writeln!(self.body, "typedef uint32_t {name};\n");
            }
            TypeKind::Record { sized, fields } => {
                let members = c_abi::record_members(self.model, *sized, fields)?;
                self.doc(&def.doc, "");
                self.structure(name, &members, fields)?;
            }
            TypeKind::Options { fields } => {
                let bits: Vec<(&Field, u32)> =
                    fields.iter().filter_map(|field| field.bit.get().map(|bit| (field, bit))).collect();
                let mut members = vec![Member { name: "size".to_owned(), ty: c_abi::size() }];
                if !bits.is_empty() {
                    let mut constants = Vec::new();
                    for (field, bit) in &bits {
                        let constant = field.c.as_ref().and_then(|c| c.bit.as_ref());
                        let constant = constant.ok_or_else(|| format!("`{}.{}` has no C bit", def.id, field.name))?;
                        constants.push((&field.doc, format!("{constant} = 1U << {bit}")));
                    }
                    let field_type = c_name(def.c.field.as_ref(), def, "mask bit enum")?;
                    let fields_type = c_name(def.c.fields.as_ref(), def, "mask")?;
                    let summary = format!("The fields that {name} sets.");
                    self.doc(&Doc { summary, ..Doc::default() }, "");
                    self.enumeration(field_type, &constants);
                    let summary = format!("A set of {field_type} bits.");
                    self.doc(&Doc { summary, ..Doc::default() }, "");
                    let _ = writeln!(self.body, "typedef uint32_t {fields_type};\n");
                    members.push(Member { name: "fields".to_owned(), ty: CType::named(fields_type) });
                }
                for field in fields {
                    members.extend(c_abi::field_members(self.model, field)?);
                }
                self.doc(&def.doc, "");
                self.structure(name, &members, fields)?;
            }
            TypeKind::Union { variants, .. } => {
                let kinds = variants
                    .iter()
                    .map(|variant| (&variant.doc, format!("{} = {}", variant.c, variant.value)))
                    .collect::<Vec<_>>();
                let kind = c_name(def.c.kind.as_ref(), def, "kind enum")?;
                let data = c_name(def.c.data.as_ref(), def, "data union")?;
                let summary = format!("The kind of a {name}.");
                self.doc(&Doc { summary, ..Doc::default() }, "");
                self.enumeration(kind, &kinds);
                let mut members = Vec::new();
                for variant in variants {
                    members.push(Member {
                        name: variant.name.clone(),
                        ty: c_abi::value(self.model, &variant.payload, Place::Field)?,
                    });
                }
                let summary = format!("The data of a {name}, which its kind selects.");
                self.doc(&Doc { summary, ..Doc::default() }, "");
                self.aggregate("union", data, &members, &[]);
                let members = [
                    Member { name: "size".to_owned(), ty: c_abi::size() },
                    Member { name: "kind".to_owned(), ty: CType::named(kind) },
                    Member { name: "data".to_owned(), ty: CType::named(data) },
                ];
                self.doc(&def.doc, "");
                self.aggregate("struct", name, &members, &[]);
            }
            TypeKind::Newtype { inner } => {
                let inner = c_abi::value(self.model, inner, Place::Field)?;
                self.doc(&def.doc, "");
                let _ = writeln!(self.body, "typedef {};\n", inner.declare(name));
            }
            TypeKind::Callback { params, returns, .. } => {
                let lifetimes: Vec<String> = lent(params)
                    .map(|(names, several)| {
                        let verb = if several { "stay" } else { "stays" };
                        format!("{names} {verb} valid until the callback returns.")
                    })
                    .into_iter()
                    .collect();
                let params = c_abi::callback_params(self.model, params)?;
                let returns = match returns {
                    Some(returns) => c_abi::value(self.model, returns, Place::Field)?.c(),
                    None => "void".to_owned(),
                };
                self.doc_with(&def.doc, &[], &[], &lifetimes, "");
                let params = self.declare_all(&params);
                let declaration = call_like(&format!("typedef {returns} (*{name})"), &params, ";");
                let _ = writeln!(self.body, "{declaration}\n");
            }
            TypeKind::Registration { callback, fields, .. } => {
                let TypeKind::Callback { synchronous, .. } = self.model.ty(callback)?.kind else {
                    return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
                };
                let members = c_abi::registration_members(self.model, callback, synchronous, fields)?;
                self.doc(&def.doc, "");
                self.structure(name, &members, fields)?;
            }
        }
        Ok(())
    }

    fn function(&mut self, function: &Function) -> Result<(), String> {
        let signature = c_abi::signature(self.model, function)?;
        let mut lifetimes = Vec::new();
        if let Some((names, _)) = lent(&function.params) {
            lifetimes.push(format!("The library uses {names} only until the function returns."));
        }
        if let Some(word) = c_abi::returned_text(function) {
            lifetimes.push(c_abi::returned_text_lifetimes(word));
        }
        if let Some(TypeRef::Completion(Some(value))) = &function.result {
            let item = c_abi::completion_value(self.model, value)?;
            self.note(&item);
            lifetimes.push(format!(
                "On success, the completion result's `value` points to one `{}`, which stays valid until the callback \
                 returns.",
                item.c()
            ));
        }
        self.doc_with(&function.doc, &function.errors, &function.completion_errors, &lifetimes, "");
        self.declare_function(&function.c, &signature);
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
        let returns = match signature.returns {
            Returns::Status => "mln_status",
            Returns::Void => "void",
        };
        let params = self.declare_all(&signature.params);
        let declaration = call_like(&format!("MLN_API {returns} {name}"), &params, " MLN_NOEXCEPT;");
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
            CType::Pointer { to, .. } => self.note(to),
            CType::Void => {}
        }
    }

    /// `typedef enum name : uint32_t { .. } name;`.
    fn enumeration(&mut self, name: &str, constants: &[(&Doc, String)]) {
        let _ = writeln!(self.body, "typedef enum {name} : uint32_t {{");
        for (doc, constant) in constants {
            self.doc(doc, "  ");
            let _ = writeln!(self.body, "{},", wrap_terms(&format!("  {constant}")));
        }
        let _ = writeln!(self.body, "}} {name};\n");
    }

    /// A struct whose last members are those of `fields`, each field's doc
    /// on its first member.
    fn structure(&mut self, name: &str, members: &[Member], fields: &[Field]) -> Result<(), String> {
        let mut docs = Vec::new();
        for field in fields {
            let count = c_abi::field_members(self.model, field)?.len();
            docs.push(Some(&field.doc));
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
        let width = WIDTH - indent.len() - 3;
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
    let names: Vec<String> =
        params.iter().filter(|param| param.pass == Pass::Lent).map(|param| format!("`{}`", param.name)).collect();
    let (last, others) = names.split_last()?;
    let list = if others.is_empty() { last.clone() } else { format!("{} and {last}", others.join(", ")) };
    Some((list, !others.is_empty()))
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

/// A constant's line, with an expression of `|` terms wrapped onto
/// continuation lines when it would pass the width.
fn wrap_terms(line: &str) -> String {
    if line.len() < WIDTH {
        return line.to_owned();
    }
    let mut out = String::new();
    let mut current = String::new();
    for (index, term) in line.split(" | ").enumerate() {
        let piece = if index == 0 { term.to_owned() } else { format!(" {term}") };
        if !current.is_empty() && current.len() + piece.len() + 2 > WIDTH {
            out.push_str(&current);
            out.push_str(" |\n");
            current = format!("    {}", piece.trim_start());
        } else {
            if index > 0 {
                current.push_str(" |");
            }
            current.push_str(&piece);
        }
    }
    out.push_str(&current);
    out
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
    fn long_constants_wrap_after_their_operators() {
        let line = "  MLN_LOG_SEVERITY_FLAG_ALL = MLN_LOG_SEVERITY_FLAG_INFO | MLN_LOG_SEVERITY_FLAG_WARNING | MLN_LOG_SEVERITY_FLAG_ERROR";
        assert_eq!(
            wrap_terms(line),
            "  MLN_LOG_SEVERITY_FLAG_ALL = MLN_LOG_SEVERITY_FLAG_INFO |\n    MLN_LOG_SEVERITY_FLAG_WARNING | MLN_LOG_SEVERITY_FLAG_ERROR"
        );
    }
}
