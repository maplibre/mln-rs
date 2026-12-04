//! A module's C header: an include guard and `extern "C"`, the headers it
//! needs, and its declarations, each type after the types it names and
//! otherwise in source order, then its functions in source order. Docs come
//! from the model: an intra-doc link names the C item, `# Errors` becomes
//! `Returns:` and `# Completion errors` `Completes with:`.
//!
//! An object's handle is declared in `base.h`, which every header includes.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use mln_ffi_model::schema::{Doc, ErrorDoc, Field, Function, Module, Phases, Role, TypeDef, TypeKind, TypeRef};

use super::lower::{self, CType, Member, Place, Returns, Signature};
use super::{Model, names, reflow, status};

/// The column that lines end by.
const WIDTH: usize = 80;

/// The header of `module`.
///
/// # Errors
///
/// When an item has no C form.
pub(crate) fn module(model: &Model<'_>, module: &Module) -> Result<String, String> {
    let mut header = Header { model, module: &module.name, body: String::new(), used: BTreeSet::new() };
    for def in ordered_types(model, &module.name) {
        header.type_def(def)?;
    }
    for function in model.api.functions.iter().filter(|function| function.module == module.name) {
        header.function(function)?;
        if function.role == Role::Constructor
            && let Some(owner) = &function.owner
            && is_last_constructor(model, function)
            && matches!(model.ty(owner)?.kind, TypeKind::Object { phases: Phases::One })
        {
            header.single_phase_release(owner);
        }
    }
    Ok(header.finish(&module.doc))
}

/// Whether `function` is the last constructor of its owner, after which the
/// owner's synthesized release goes.
fn is_last_constructor(model: &Model<'_>, function: &Function) -> bool {
    let last =
        model.api.functions.iter().rfind(|other| other.role == Role::Constructor && other.owner == function.owner);
    last.is_some_and(|last| last.id == function.id)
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
        TypeKind::Registration { callback, fields } => {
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

impl Header<'_> {
    fn type_def(&mut self, def: &TypeDef) -> Result<(), String> {
        let name = names::type_name(&def.id);
        match &def.kind {
            TypeKind::Object { .. } => {}
            TypeKind::Enum { values, .. } => {
                let constants = values
                    .iter()
                    .map(|value| (&value.doc, format!("{} = {}", names::constant(&def.id, &value.name), value.value)))
                    .collect::<Vec<_>>();
                self.doc(&def.doc, &[], &[], "");
                self.enumeration(&name, &constants);
            }
            TypeKind::Flags { of, offset, constants } => {
                let TypeKind::Enum { values, .. } = &self.model.ty(of)?.kind else {
                    return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
                };
                let bit = |value: &str| match offset {
                    0 => format!("1U << {}", names::constant(of, value)),
                    offset => format!("1U << ({} - {offset})", names::constant(of, value)),
                };
                let mut items: Vec<(&Doc, String)> = values
                    .iter()
                    .map(|value| {
                        (&value.doc, format!("{} = {}", names::flag_constant(of, &value.name), bit(&value.name)))
                    })
                    .collect();
                for constant in constants {
                    let terms: Vec<String> =
                        constant.values.iter().map(|value| names::flag_constant(of, value)).collect();
                    items.push((
                        &constant.doc,
                        format!("{} = {}", names::flag_constant(of, &constant.name), terms.join(" | ")),
                    ));
                }
                let summary = format!("A bit of {}: one {}.", names::flags_type(of), names::type_name(of));
                self.doc(&Doc { summary, ..Doc::default() }, &[], &[], "");
                self.enumeration(&names::flag_type(of), &items);
                self.doc(&def.doc, &[], &[], "");
                let _ = writeln!(self.body, "typedef uint32_t {};\n", names::flags_type(of));
            }
            TypeKind::Record { sized, fields } => {
                let members = lower::record_members(self.model, *sized, fields)?;
                self.doc(&def.doc, &[], &[], "");
                self.structure(&name, &members, fields, 0);
            }
            TypeKind::Options { fields } => {
                let bits: Vec<(&Field, u32)> =
                    fields.iter().filter_map(|field| field.bit.get().map(|bit| (field, bit))).collect();
                let mut members = vec![Member { name: "size".to_owned(), ty: lower::size() }];
                if !bits.is_empty() {
                    let constants = bits
                        .iter()
                        .map(|(field, bit)| {
                            (&field.doc, format!("{} = 1U << {bit}", names::field_constant(&def.id, &field.name)))
                        })
                        .collect::<Vec<_>>();
                    let summary = format!("A field of {name}, as a bit of its `fields`.");
                    self.doc(&Doc { summary, ..Doc::default() }, &[], &[], "");
                    self.enumeration(&names::field_type(&def.id), &constants);
                    let summary = format!("The fields that a {name} sets.");
                    self.doc(&Doc { summary, ..Doc::default() }, &[], &[], "");
                    let _ = writeln!(self.body, "typedef uint32_t {};\n", names::fields_type(&def.id));
                    members.push(Member { name: "fields".to_owned(), ty: CType::named(names::fields_type(&def.id)) });
                }
                let prefix = members.len();
                for field in fields {
                    let ty = match &field.ty {
                        TypeRef::Optional(inner) => inner,
                        ty => ty,
                    };
                    members.push(Member { name: field.name.clone(), ty: lower::value(self.model, ty, Place::Field)? });
                }
                self.doc(&def.doc, &[], &[], "");
                self.structure(&name, &members, fields, prefix);
            }
            TypeKind::Union { variants, .. } => {
                let kinds = variants
                    .iter()
                    .map(|variant| {
                        (
                            &variant.doc,
                            format!(
                                "{} = {}",
                                names::constant(&names::union_kind(&def.id), &variant.name),
                                variant.value
                            ),
                        )
                    })
                    .collect::<Vec<_>>();
                let summary = format!("The kind of a {name}.");
                self.doc(&Doc { summary, ..Doc::default() }, &[], &[], "");
                self.enumeration(&names::union_kind(&def.id), &kinds);
                let mut members = Vec::new();
                for variant in variants {
                    members.push(Member {
                        name: variant.name.clone(),
                        ty: lower::value(self.model, &variant.payload, Place::Field)?,
                    });
                }
                let summary = format!("The data of a {name}, which its kind selects.");
                self.doc(&Doc { summary, ..Doc::default() }, &[], &[], "");
                self.aggregate("union", &names::union_data(&def.id), &members, &[]);
                let members = [
                    Member { name: "size".to_owned(), ty: lower::size() },
                    Member { name: "kind".to_owned(), ty: CType::named(names::union_kind(&def.id)) },
                    Member { name: "data".to_owned(), ty: CType::named(names::union_data(&def.id)) },
                ];
                self.doc(&def.doc, &[], &[], "");
                self.aggregate("struct", &name, &members, &[]);
            }
            TypeKind::Newtype { inner } => {
                let inner = lower::value(self.model, inner, Place::Field)?;
                self.doc(&def.doc, &[], &[], "");
                let _ = writeln!(self.body, "typedef {};\n", inner.declare(&name));
            }
            TypeKind::Callback { params, returns, .. } => {
                let params = lower::callback_params(self.model, params)?;
                let returns = match returns {
                    Some(returns) => lower::value(self.model, returns, Place::Field)?.c(),
                    None => "void".to_owned(),
                };
                self.doc(&def.doc, &[], &[], "");
                let params = self.declare_all(&params);
                let declaration = call_like(&format!("typedef {returns} (*{name})"), &params, ";");
                let _ = writeln!(self.body, "{declaration}\n");
            }
            TypeKind::Registration { callback, fields } => {
                let TypeKind::Callback { synchronous, .. } = self.model.ty(callback)?.kind else {
                    return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
                };
                let members = lower::registration_members(self.model, callback, synchronous, fields)?;
                let prefix = members.len() - fields.len();
                self.doc(&def.doc, &[], &[], "");
                self.structure(&name, &members, fields, prefix);
            }
        }
        Ok(())
    }

    fn function(&mut self, function: &Function) -> Result<(), String> {
        let signature = lower::signature(self.model, function)?;
        self.doc(&function.doc, &function.errors, &function.completion_errors, "");
        self.declare_function(&names::function(function), &signature);
        Ok(())
    }

    fn single_phase_release(&mut self, owner: &str) {
        let summary = format!("Releases a {}.", names::type_name(owner));
        self.doc(&Doc { summary, ..Doc::default() }, &[], &[], "");
        self.declare_function(&format!("mln_{owner}_release"), &lower::single_phase_release(owner));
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
            self.doc(doc, &[], &[], "  ");
            let _ = writeln!(self.body, "{},", wrap_terms(&format!("  {constant}")));
        }
        let _ = writeln!(self.body, "}} {name};\n");
    }

    /// A struct whose members from `prefix` on are `fields`, with their
    /// docs.
    fn structure(&mut self, name: &str, members: &[Member], fields: &[Field], prefix: usize) {
        let docs: Vec<&Doc> = fields.iter().map(|field| &field.doc).collect();
        let mut all_docs = vec![None; prefix];
        all_docs.extend(docs.into_iter().map(Some));
        self.aggregate("struct", name, members, &all_docs);
    }

    fn aggregate(&mut self, keyword: &str, name: &str, members: &[Member], docs: &[Option<&Doc>]) {
        let _ = writeln!(self.body, "typedef {keyword} {name} {{");
        for (index, member) in members.iter().enumerate() {
            if let Some(Some(doc)) = docs.get(index) {
                self.doc(doc, &[], &[], "  ");
            }
            self.note(&member.ty);
            let _ = writeln!(self.body, "  {};", member.ty.declare(&member.name));
        }
        let _ = writeln!(self.body, "}} {name};\n");
    }

    /// A doc comment at `indent`: the summary, the body, and the sections in
    /// their order. An empty doc writes nothing.
    fn doc(&mut self, doc: &Doc, errors: &[ErrorDoc], completion_errors: &[ErrorDoc], indent: &str) {
        let width = WIDTH - indent.len() - 3;
        let mut paragraphs = Vec::new();
        for text in [&doc.summary, &doc.body] {
            paragraphs.extend(reflow(&self.model.text(text), width));
        }
        let mut section = |title: &str, text: &str| {
            let mut lines = vec![format!("{title}:")];
            for (index, paragraph) in reflow(text, width).into_iter().enumerate() {
                if index > 0 {
                    lines.push(String::new());
                }
                lines.extend(paragraph);
            }
            paragraphs.push(lines);
        };
        if let Some(threads) = &doc.sections.threads {
            section("Threads", &self.model.text(threads));
        }
        let bullets = |errors: &[ErrorDoc]| {
            let lines: Vec<String> = errors
                .iter()
                .map(|error| format!("- {} {}", status(error.kind), self.model.text(&error.doc)))
                .collect();
            lines.join("\n")
        };
        if !errors.is_empty() {
            section("Returns", &bullets(errors));
        }
        if !completion_errors.is_empty() {
            section("Completes with", &bullets(completion_errors));
        }
        if let Some(lifetimes) = &doc.sections.lifetimes {
            section("Lifetimes", &self.model.text(lifetimes));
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
        for paragraph in reflow(&self.model.text(&doc.summary), WIDTH - 3) {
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
            let module = def.module.as_str();
            modules.insert(names::type_name(&def.id), module);
            match &def.kind {
                TypeKind::Flags { of, .. } => {
                    modules.insert(names::flag_type(of), module);
                    modules.insert(names::flags_type(of), module);
                }
                TypeKind::Union { .. } => {
                    modules.insert(names::union_kind(&def.id), module);
                    modules.insert(names::union_data(&def.id), module);
                }
                TypeKind::Options { .. } => {
                    modules.insert(names::field_type(&def.id), module);
                    modules.insert(names::fields_type(&def.id), module);
                }
                _ => {}
            }
            // Handles are base.h's.
            if matches!(def.kind, TypeKind::Object { .. }) {
                modules.remove(&names::type_name(&def.id));
            }
        }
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
