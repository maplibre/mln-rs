//! The model's types in C#: each public declaration, the C structs that
//! the model's C projection lays out, and `Codec`'s conversions between
//! them.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mln_ffi_model::schema::{
    Doc, EnumValue, Field, FlagBit, FlagConstant, Phases, Repr, Role, TypeDef, TypeKind, TypeRef, Variant,
};

use super::c_abi::{self, CType, Member, Place};
use super::docs::Extra;
use super::{Emitter, ModuleFiles, names};

/// How a record or options type declares its fields.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    /// A positional record, whose constructor takes every field.
    Positional,
    /// `init` properties, each with its default or `required`.
    Properties,
}

/// Which way a value converts.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Way {
    Encode,
    Decode,
}

impl Emitter<'_, '_> {
    /// The public declaration of `def`, which is empty for a type that the
    /// binding has no declaration of: a stream's callback or registration,
    /// and rules or an item that C flattens.
    pub(super) fn ty(&self, def: &TypeDef) -> Result<String, String> {
        match &def.kind {
            TypeKind::Enum { values, .. } => Ok(self.enumeration(def, values)),
            TypeKind::Flags { of, offset, repr, bits, constants } => {
                self.flags(def, of.as_deref(), *offset, *repr, bits, constants)
            }
            TypeKind::Record { fields, .. } => {
                if c_abi::flattened_only(self.model, def) && !self.stream_item(&def.id) && !self.rules(&def.id) {
                    return Ok(String::new());
                }
                if self.rules(&def.id) {
                    // A registration holds the rules' fields.
                    return Ok(String::new());
                }
                self.record(def, fields)
            }
            TypeKind::Options { fields, .. } => self.record(def, fields),
            TypeKind::Union { variants, .. } => self.union(def, variants),
            TypeKind::Newtype { inner } => self.newtype(def, inner),
            TypeKind::Object { phases } => self.object(def, *phases),
            TypeKind::Callback { synchronous: true, params, returns, method_doc, .. } => {
                self.delegate(def, params, returns.as_ref(), method_doc)
            }
            TypeKind::Callback { stream: Some(_), .. } => Ok(String::new()),
            TypeKind::Callback { .. } => {
                Err(format!("`{}` is called later without a stream, which the .NET binding has no form for", def.id))
            }
            TypeKind::Registration { callback, optional_callback, fields, .. } => {
                if self.streamed(callback)? {
                    return Ok(String::new());
                }
                self.registration(def, callback, *optional_callback, fields)
            }
        }
    }

    /// The head of `def`'s declaration, such as `public sealed record
    /// MapOptions`: `partial` when a module's class is the type too, whose
    /// file declares the module's members.
    pub(super) fn head(&self, def: &TypeDef) -> String {
        let name = names::ty(&def.id);
        let partial = if self.module_type(def) { "partial " } else { "" };
        match &def.kind {
            TypeKind::Union { .. } => format!("public abstract {partial}record {name}"),
            TypeKind::Newtype { .. } => format!("public readonly {partial}record struct {name}"),
            TypeKind::Record { .. } if self.record_struct(&def.id) => {
                format!("public readonly {partial}record struct {name}")
            }
            TypeKind::Object { .. } => format!("public sealed partial class {name}"),
            _ => format!("public sealed {partial}record {name}"),
        }
    }

    /// Whether `def` is a module's class too, as the type of the module's
    /// name, when the module has free functions or constants.
    pub(super) fn module_type(&self, def: &TypeDef) -> bool {
        self.api()
            .modules
            .iter()
            .any(|module| names::pascal(&module.name) == names::ty(&def.id) && self.module_has_members(&module.name))
    }

    /// Whether `id` is a synchronous callback's rules, whose fields its
    /// registrations hold.
    pub(super) fn rules(&self, id: &str) -> bool {
        self.api()
            .types
            .iter()
            .any(|def| matches!(&def.kind, TypeKind::Callback { rules: Some(rules), .. } if rules == id))
    }

    /// Whether the calls of callback `id` are a stream's items.
    pub(super) fn streamed(&self, id: &str) -> Result<bool, String> {
        Ok(matches!(self.model.ty(id)?.kind, TypeKind::Callback { synchronous: false, .. }))
    }

    fn enumeration(&self, def: &TypeDef, values: &[EnumValue]) -> String {
        let name = names::ty(&def.id);
        let mut source = self.doc(&def.doc, &Extra::default(), 0);
        let _ = write!(source, "public enum {name} : uint\n{{\n");
        for (index, value) in values.iter().enumerate() {
            if index > 0 {
                source.push('\n');
            }
            source.push_str(&self.doc(&value.doc, &Extra::default(), 4));
            let _ = writeln!(source, "    {} = {},", names::pascal(&value.name), value.value);
        }
        source.push_str("}\n");
        source
    }

    fn flags(
        &self,
        def: &TypeDef,
        of: Option<&str>,
        offset: u32,
        repr: Repr,
        own: &[FlagBit],
        constants: &[FlagConstant],
    ) -> Result<String, String> {
        let name = names::ty(&def.id);
        let (ty, one) = if repr.bits() == 64 { ("ulong", "1UL") } else { ("uint", "1U") };
        // Each bit's name and doc, by bit.
        let mut bits: BTreeMap<u32, (&str, &Doc)> = BTreeMap::new();
        if let Some(of) = of {
            let TypeKind::Enum { values, .. } = &self.model.ty(of)?.kind else {
                return Err(format!("`{}` is a set of `{of}`, which is no enum", def.id));
            };
            for value in values {
                if let Some(bit) = value.value.checked_sub(offset) {
                    bits.insert(bit, (&value.name, &value.doc));
                }
            }
        } else {
            for bit in own {
                bits.insert(bit.bit, (&bit.name, &bit.doc));
            }
        }
        if bits.keys().any(|bit| *bit >= repr.bits()) {
            return Err(format!("`{}` has a bit past its {ty}'s", def.id));
        }
        let mut source = self.doc(&def.doc, &Extra::default(), 0);
        let _ = write!(source, "[Flags]\npublic enum {name} : {ty}\n{{\n");
        let taken = |member: &str| {
            bits.values().any(|(bit, _)| names::pascal(bit) == member)
                || constants.iter().any(|constant| names::pascal(&constant.name) == member)
        };
        if !taken("None") {
            source.push_str("    /// <summary>No bits.</summary>\n    None = 0,\n");
        }
        for (bit, (value, doc)) in &bits {
            if !source.ends_with("{\n") {
                source.push('\n');
            }
            source.push_str(&self.doc(doc, &Extra::default(), 4));
            let _ = writeln!(source, "    {} = {one} << {bit},", names::pascal(value));
        }
        for constant in constants {
            if bits.values().any(|(bit, _)| *bit == constant.name) {
                return Err(format!("`{}.{}` names both a bit and a set", def.id, constant.name));
            }
            source.push('\n');
            source.push_str(&self.doc(&constant.doc, &Extra::default(), 4));
            let set: Vec<String> = constant.values.iter().map(|value| names::pascal(value)).collect();
            let set = if set.is_empty() { "0".to_owned() } else { set.join(" | ") };
            let _ = writeln!(source, "    {} = {set},", names::pascal(&constant.name));
        }
        source.push_str("}\n");
        Ok(source)
    }

    fn newtype(&self, def: &TypeDef, inner: &TypeRef) -> Result<String, String> {
        let ty = self.cs(inner)?;
        let mut source = self.doc(&def.doc, &Extra::default(), 0);
        let _ =
            writeln!(source, "/// <param name=\"Value\">The value that the {} names.</param>", super::words(&def.id));
        let _ = writeln!(source, "{}({ty} Value);", self.head(def));
        Ok(source)
    }

    /// How record or options `def` declares its fields: options, a record
    /// with optional fields and a registration as properties, and any other
    /// record positionally.
    pub(super) fn shape(def: &TypeDef) -> Shape {
        match &def.kind {
            TypeKind::Record { fields, .. }
                if def.c.fields.is_none() && !fields.iter().any(|field| field.bit.get().is_some()) =>
            {
                Shape::Positional
            }
            _ => Shape::Properties,
        }
    }

    /// The .NET name of `field` of `def`: its own, but where that's the
    /// type's.
    pub(super) fn member(def: &TypeDef, field: &str) -> String {
        let name = names::pascal(field);
        if name == names::ty(&def.id) { format!("{name}Value") } else { name }
    }

    fn record(&self, def: &TypeDef, fields: &[Field]) -> Result<String, String> {
        let options = matches!(def.kind, TypeKind::Options { .. });
        match Self::shape(def) {
            Shape::Positional => {
                let mut params = Vec::new();
                let mut docs = Vec::new();
                for field in fields {
                    let member = Self::member(def, &field.name);
                    params.push(format!("{} {member}", self.field_type(field)?));
                    docs.push((member, &field.doc));
                }
                let extra = Extra { param_docs: docs, ..Extra::default() };
                let mut source = self.doc(&def.doc, &extra, 0);
                let head = format!("{}(", self.head(def));
                let one_line = format!("{head}{});", params.join(", "));
                if one_line.len() <= 100 {
                    source.push_str(&one_line);
                    source.push('\n');
                } else {
                    let _ = writeln!(source, "{head}\n    {});", params.join(",\n    "));
                }
                Ok(source)
            }
            Shape::Properties => {
                let mut source = self.doc(&def.doc, &Extra::default(), 0);
                let _ = write!(source, "{}\n{{\n", self.head(def));
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        source.push('\n');
                    }
                    source.push_str(&self.property(def, field, options, false)?);
                }
                source.push_str("}\n");
                Ok(source)
            }
        }
    }

    /// An `init` property of `field`, with its default: none for an
    /// optional, empty lists, and default options. Any other field of a
    /// record or options is `required`, and a rule has its type's default.
    fn property(&self, def: &TypeDef, field: &Field, options: bool, rule: bool) -> Result<String, String> {
        let mut source = self.doc(&field.doc, &Extra::default(), 4);
        let ty = self.field_type(field)?;
        let member = Self::member(def, &field.name);
        let default = self.default(field, options || rule)?;
        let required = if default.is_none() && !rule && !Self::nullable(&field.ty) { "required " } else { "" };
        let initializer = default.map_or_else(String::new, |default| format!(" = {default};"));
        let _ = writeln!(source, "    public {required}{ty} {member} {{ get; init; }}{initializer}");
        Ok(source)
    }

    /// Whether a value of `ty`'s .NET type holds none.
    fn nullable(ty: &TypeRef) -> bool {
        matches!(ty, TypeRef::Optional(_) | TypeRef::Json | TypeRef::Wake | TypeRef::Bytes)
    }

    /// The initializer of options `field`'s default, if it has one besides
    /// its type's.
    fn default(&self, field: &Field, options: bool) -> Result<Option<String>, String> {
        if !options {
            return Ok(None);
        }
        Ok(match &field.ty {
            TypeRef::List(_) => Some("[]".to_owned()),
            TypeRef::String => Some("\"\"".to_owned()),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Options { .. } if self.defaults(id)? => Some("new()".to_owned()),
                    _ => None,
                }
            }
            _ => None,
        })
    }

    /// Whether every field of options `id` has a default, so that `new()`
    /// makes them.
    pub(super) fn defaults(&self, id: &str) -> Result<bool, String> {
        let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind else { return Ok(false) };
        for field in fields {
            if self.default(field, true)?.is_none() && !Self::nullable(&field.ty) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// The .NET type of `field`.
    pub(super) fn field_type(&self, field: &Field) -> Result<String, String> {
        self.cs(&field.ty)
    }

    fn union(&self, def: &TypeDef, variants: &[Variant]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut source = self.doc(&def.doc, &Extra::default(), 0);
        let _ = write!(source, "{}\n{{\n    private protected {name}()\n    {{\n    }}\n", self.head(def));
        let nested: Vec<String> = variants.iter().map(|variant| Self::variant_name(def, variant)).collect();
        for (variant, nested_name) in variants.iter().zip(&nested) {
            source.push('\n');
            let extra = Extra { platforms: variant.platforms.as_deref(), ..Extra::default() };
            source.push_str(&self.doc(&variant.doc, &extra, 4));
            match &variant.payload {
                Some(payload) => {
                    let ty = qualified(&self.cs(payload)?, &nested);
                    let _ = writeln!(source, "    public sealed record {nested_name}({ty} Value) : {name};");
                }
                None => {
                    let _ = writeln!(source, "    public sealed record {nested_name} : {name};");
                }
            }
        }
        source.push_str("}\n");
        Ok(source)
    }

    /// The nested record of `variant` of union `def`: its name, but where
    /// that's the union's.
    pub(super) fn variant_name(def: &TypeDef, variant: &Variant) -> String {
        let name = names::pascal(&variant.name);
        if name == names::ty(&def.id) { format!("{name}Variant") } else { name }
    }

    fn delegate(
        &self,
        def: &TypeDef,
        params: &[mln_ffi_model::schema::Param],
        returns: Option<&TypeRef>,
        method_doc: &Doc,
    ) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut list = Vec::new();
        let mut names_of = Vec::new();
        for param in params {
            list.push(format!("{} {}", self.cs(&param.ty)?, names::camel(&param.name)));
            names_of.push(param.name.as_str());
        }
        let returns = match returns {
            Some(ty) => self.cs(ty)?,
            None => "void".to_owned(),
        };
        let mut notes = vec![
            "The library calls it on its own thread, and waits for it to return. An exception that it throws \
             answers the library with a failure, and goes to `Callbacks.ExceptionThrown`."
                .to_owned(),
        ];
        if !method_doc.is_empty() {
            notes.insert(0, [method_doc.summary.as_str(), method_doc.body.as_str()].join("\n\n"));
        }
        let extra = Extra { notes, params: names_of, ..Extra::default() };
        let mut source = self.doc(&def.doc, &extra, 0);
        let _ = writeln!(source, "public delegate {returns} {name}({});", list.join(", "));
        Ok(source.replace("`Callbacks.ExceptionThrown`", "<see cref=\"Callbacks.ExceptionThrown\"/>"))
    }

    fn registration(
        &self,
        def: &TypeDef,
        callback: &str,
        optional_callback: bool,
        fields: &[Field],
    ) -> Result<String, String> {
        if let Some(reason) = self.skipped_types.get(callback) {
            return Err(format!("`{callback}` is left out: {reason}"));
        }
        let rules = c_abi::rules_fields(self.model, callback)?;
        let callback_type = names::ty(callback);
        let mut source = self.doc(&def.doc, &Extra::default(), 0);
        let _ = write!(source, "{}\n{{\n", self.head(def));
        if optional_callback || !rules.is_empty() {
            let doc = if rules.is_empty() {
                "The callback, or none for none."
            } else {
                "The callback, or none for the rules that stand in for it."
            };
            let _ = writeln!(
                source,
                "    /// <summary>{doc}</summary>\n    public {callback_type}? Callback {{ get; init; }}"
            );
        } else {
            let _ = writeln!(
                source,
                "    /// <summary>The callback.</summary>\n    public required {callback_type} Callback {{ get; init; }}"
            );
        }
        for field in &rules {
            source.push('\n');
            source.push_str(&self.property(def, field, false, true)?);
        }
        for field in fields {
            source.push('\n');
            source.push_str(&self.property(def, field, true, false)?);
        }
        source.push_str("}\n");
        Ok(source)
    }

    fn object(&self, def: &TypeDef, phases: Phases) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut source = self.doc(&def.doc, &Extra::default(), 0);
        let interfaces = if phases == Phases::Two { "IDisposable, IAsyncDisposable" } else { "IDisposable" };
        let _ = write!(
            source,
            "public sealed partial class {name} : {interfaces}\n{{\n    internal {name}(ObjectHandle handle)\n    {{\n        Handle = handle;\n        Objects.Register(handle, this);\n    }}\n\n    internal ObjectHandle Handle {{ get; }}\n"
        );
        let members = self.object_members(def, &def.module)?;
        if !members.is_empty() {
            source.push('\n');
            source.push_str(&members);
        }
        source.push('\n');
        source.push_str(&self.teardown(def, phases)?);
        source.push_str("}\n");
        Ok(source)
    }

    /// The members that end object `def`: `Dispose`, and with two phases
    /// `DisposeAsync`.
    fn teardown(&self, def: &TypeDef, phases: Phases) -> Result<String, String> {
        let functions = || self.api().functions.iter().filter(|function| function.owner.as_deref() == Some(&def.id));
        let retiring: Vec<String> = functions()
            .filter(|function| function.retires && !self.skipped_functions.contains_key(&function.id))
            .map(|function| format!("<see cref=\"{}\"/>", Self::function_name(function)))
            .collect();
        let after = if retiring.is_empty() {
            String::new()
        } else {
            format!(
                " It does nothing after {}, which end the object too.",
                super::super::text::join_and(&retiring).replace(" and ", " or ")
            )
        };
        if phases == Phases::One {
            let body = match &def.c.release {
                Some(release) => format!("Handle.ReleaseWith(&NativeMethods.{release})"),
                None => "Handle.Dispose()".to_owned(),
            };
            let summary = match &def.c.release {
                Some(_) => "Releases the object.",
                None => "Ends the object, as the library does once nothing holds it.",
            };
            return Ok(format!(
                "    /// <summary>{summary}{after}</summary>\n    public unsafe void Dispose() => {body};\n"
            ));
        }
        let dispose = functions()
            .find(|function| function.role == Role::Dispose)
            .ok_or_else(|| format!("`{}` has two phases but no dispose", def.id))?;
        let release = functions()
            .find(|function| function.role == Role::Release)
            .ok_or_else(|| format!("`{}` has two phases but no release", def.id))?;
        let release_name = Self::function_name(release);
        Ok(format!(
            "    /// <summary>\n    /// Disposes the object at once, as <c>{}</c> does, and lets its teardown finish in the\n    /// background. From a thread that can't dispose it, the binding leaves the object to the\n    /// library, which retires it without another call into the graphics API.\n    /// </summary>\n    public unsafe void Dispose() => Handle.DisposeWith(&NativeMethods.{});\n\n    /// <summary>\n    /// Releases the object with <see cref=\"{release_name}\"/>, and waits for its teardown, or\n    /// disposes it where it can't be released.\n    /// </summary>\n    public async ValueTask DisposeAsync()\n    {{\n        try\n        {{\n            await {release_name}().ConfigureAwait(false);\n        }}\n        catch (Exception exception) when (exception is IMapLibreException)\n        {{\n            Dispose();\n        }}\n    }}\n",
            dispose.c, dispose.c
        ))
    }

    /// The methods of object `def` that `module` declares.
    pub(super) fn object_members(&self, def: &TypeDef, module: &str) -> Result<String, String> {
        let mut source = String::new();
        for function in self.api().functions.iter().filter(|function| {
            function.owner.as_deref() == Some(def.id.as_str())
                && function.module == module
                && !matches!(function.role, Role::Dispose)
        }) {
            if self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            if !source.is_empty() {
                source.push('\n');
            }
            source.push_str(&self.function(function, 4)?);
        }
        Ok(source)
    }

    // The interop layer.

    /// Checks that `def` has the interop that its declaration needs.
    pub(super) fn interop_type(&self, def: &TypeDef) -> Result<(), String> {
        let mut files = ModuleFiles::default();
        self.interop_type_into(def, &mut files)
    }

    /// Adds `def`'s C structs, conversions and trampolines to `files`.
    pub(super) fn interop_type_into(&self, def: &TypeDef, files: &mut ModuleFiles) -> Result<(), String> {
        match &def.kind {
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                if c_abi::flattened_only(self.model, def) {
                    return Ok(());
                }
                let members = c_abi::record_members(self.model, def)?;
                files.interop.push(self.raw_struct(&def.c.name, &members, &def.doc)?);
                files.interop.extend(self.arrays(&def.c.name, def, fields)?);
                if let Some(list) = &def.c.list {
                    let members = c_abi::list_members(self.model, def)?;
                    files.interop.push(self.raw_struct(list, &members, &Doc::default())?);
                }
                if self.codec(&def.id, Way::Encode) {
                    files.codecs.push(self.record_encode(def, fields)?);
                }
                if self.codec(&def.id, Way::Decode) {
                    files.codecs.push(self.record_decode(def, fields)?);
                }
            }
            TypeKind::Union { variants, .. } => {
                let (data, members) = c_abi::union_members(self.model, def)?;
                if let Some(name) = &def.c.data {
                    files.interop.push(self.raw_union(name, &data)?);
                }
                files.interop.push(self.raw_struct(&def.c.name, &members, &def.doc)?);
                if self.codec(&def.id, Way::Encode) {
                    files.codecs.push(self.union_encode(def, variants)?);
                }
                if self.codec(&def.id, Way::Decode) {
                    files.codecs.push(self.union_decode(def, variants)?);
                }
            }
            TypeKind::Registration { callback, fields, .. } => {
                let TypeKind::Callback { synchronous, .. } = self.model.ty(callback)?.kind else {
                    return Err(format!("`{}` registers `{callback}`, which is no callback", def.id));
                };
                let members = c_abi::registration_members(self.model, callback, synchronous, fields)?;
                files.interop.push(self.raw_struct(&def.c.name, &members, &def.doc)?);
                if synchronous {
                    files.codecs.push(self.registration_encode(def, callback, fields)?);
                }
            }
            TypeKind::Callback { .. } => {
                if c_abi::callback_out(self.model, def)?.is_some_and(|out| out.name == "out_response") {
                    let response = c_abi::response(def);
                    files.interop.push(format!(
                        "/// <summary>The answer of a call of <c>{}</c>, which only the library makes.</summary>\ninternal struct {response}\n{{\n}}\n",
                        def.c.name
                    ));
                    let (function, signature, _) = c_abi::response_function(self.model, def)?;
                    files.native.push(self.import(&function, &signature)?);
                }
                files.callbacks.push(self.trampoline(def)?);
            }
            TypeKind::Object { .. } | TypeKind::Enum { .. } | TypeKind::Flags { .. } | TypeKind::Newtype { .. } => {}
        }
        Ok(())
    }

    /// The declaration of C struct `name` of `members`.
    fn raw_struct(&self, name: &str, members: &[Member], doc: &Doc) -> Result<String, String> {
        let summary = doc.summary.lines().next().unwrap_or_default();
        let mut source = if summary.is_empty() {
            format!("/// <summary>The C form of <c>{name}</c>.</summary>\n")
        } else {
            format!("/// <summary>The C form: {}</summary>\n", escape(summary))
        };
        let _ = write!(source, "internal unsafe struct {name}\n{{\n");
        for member in members {
            let ty = match &member.ty {
                CType::Array { .. } => format!("{name}_{}", member.name),
                ty => self.raw(ty)?,
            };
            let _ = writeln!(source, "    internal {ty} {};", names::escape(&member.name));
        }
        source.push_str("}\n");
        Ok(source)
    }

    /// The C union `name` of `members`, which overlap.
    fn raw_union(&self, name: &str, members: &[Member]) -> Result<String, String> {
        let mut source = format!(
            "/// <summary>The payloads of <c>{name}</c>'s kinds, which overlap.</summary>\n[StructLayout(LayoutKind.Explicit)]\ninternal unsafe struct {name}\n{{\n"
        );
        for (index, member) in members.iter().enumerate() {
            if index > 0 {
                source.push('\n');
            }
            let _ = writeln!(
                source,
                "    [FieldOffset(0)]\n    internal {} {};",
                self.raw(&member.ty)?,
                names::escape(&member.name)
            );
        }
        source.push_str("}\n");
        Ok(source)
    }

    /// The inline arrays of `def`'s fixed lists, `<struct>_<field>`.
    fn arrays(&self, name: &str, def: &TypeDef, fields: &[Field]) -> Result<Vec<String>, String> {
        let mut arrays = Vec::new();
        for field in fields {
            let (Some(capacity), TypeRef::List(item)) = (&field.capacity, &field.ty) else { continue };
            let len = self
                .model
                .constant(capacity)
                .ok_or_else(|| format!("`{}.{}` names no constant `{capacity}`", def.id, field.name))?
                .value;
            let item = self.raw(&c_abi::value(self.model, item, Place::Field)?)?;
            arrays.push(format!(
                "/// <summary>The items of <c>{name}.{}</c>.</summary>\n[InlineArray({len})]\ninternal struct {name}_{}\n{{\n    private {item} element;\n}}\n",
                field.name, field.name
            ));
        }
        Ok(arrays)
    }

    /// Whether `id` converts `way`: every value that it holds does.
    pub(super) fn codec(&self, id: &str, way: Way) -> bool {
        self.converts(&TypeRef::Ref(id.to_owned()), way, &mut Vec::new())
    }

    fn converts(&self, ty: &TypeRef, way: Way, seen: &mut Vec<String>) -> bool {
        match ty {
            TypeRef::Wake => way == Way::Encode,
            TypeRef::Optional(inner) | TypeRef::List(inner) => self.converts(inner, way, seen),
            TypeRef::Completion(_) | TypeRef::Started(_) => false,
            TypeRef::Ref(id) => {
                if seen.contains(id) || self.skipped_types.contains_key(id) && !seen.is_empty() {
                    return seen.contains(id);
                }
                seen.push(id.clone());
                let Ok(def) = self.model.ty(id) else { return false };
                match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        fields.iter().all(|field| self.converts(&field.ty, way, seen))
                    }
                    TypeKind::Union { variants, .. } => variants
                        .iter()
                        .filter_map(|variant| variant.payload.as_ref())
                        .all(|payload| self.converts(payload, way, seen)),
                    TypeKind::Registration { callback, .. } => {
                        way == Way::Encode
                            && matches!(
                                self.model.ty(callback).map(|def| &def.kind),
                                Ok(TypeKind::Callback { synchronous: true, .. })
                            )
                    }
                    TypeKind::Callback { .. } => false,
                    _ => true,
                }
            }
            _ => true,
        }
    }

    /// `Codec.Encode` of record or options `def`.
    fn record_encode(&self, def: &TypeDef, fields: &[Field]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let raw = &def.c.name;
        let options = matches!(def.kind, TypeKind::Options { .. });
        let mut body = String::new();
        let sized = matches!(def.kind, TypeKind::Record { sized: true, .. } | TypeKind::Options { sized: true, .. });
        for field in fields {
            let value = format!("value.{}", Self::member(def, &field.name));
            body.push_str(&self.field_encode(def, field, &value, options)?);
        }
        Ok(encoder(&name, raw, sized, &body))
    }

    /// The statements that set `field`'s members of `raw` from .NET
    /// `value`.
    pub(super) fn field_encode(
        &self,
        def: &TypeDef,
        field: &Field,
        value: &str,
        options: bool,
    ) -> Result<String, String> {
        let member = names::escape(&field.name);
        let count = field.c.as_ref().and_then(|c| c.count.as_deref()).map(names::escape);
        let count = || count.clone().ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name));
        let mut out = String::new();
        if let Some(bit) = field.bit.get() {
            let TypeRef::Optional(inner) = &field.ty else {
                return Err(format!("`{}.{}` has a bit but isn't optional", def.id, field.name));
            };
            let present =
                if self.value_type(inner) { format!("{value}.HasValue") } else { format!("{value} is not null") };
            let value = if self.value_type(inner) { format!("{value}.Value") } else { value.to_owned() };
            let set = match &**inner {
                TypeRef::List(item) => {
                    format!(
                        "        raw.{member} = {};\n",
                        self.list_encode(item, &value, &format!("raw.{}", count()?))?
                    )
                }
                TypeRef::Bytes => format!("        raw.{member} = scope.Bytes({value}, out raw.{});\n", count()?),
                inner => format!("        raw.{member} = {};\n", self.encode(inner, &value, Place::Field)?),
            };
            let mask = if Self::api_fields_wide(def) { "1UL" } else { "1U" };
            let set = set.lines().fold(String::new(), |mut out, line| {
                let _ = writeln!(out, "    {line}");
                out
            });
            let _ = write!(
                out,
                "        if ({present})\n        {{\n            raw.fields |= {mask} << {bit};\n{set}        }}\n"
            );
            return Ok(out);
        }
        match &field.ty {
            TypeRef::List(item) if field.capacity.is_some() => {
                let encode = self.encode(item, "item", Place::Field)?;
                let _ = writeln!(
                    out,
                    "        scope.Fixed({value}, raw.{member}, static (scope, item) => {encode}, out raw.{});",
                    count()?
                );
            }
            TypeRef::List(item) => {
                let _ = writeln!(
                    out,
                    "        raw.{member} = {};",
                    self.list_encode(item, value, &format!("raw.{}", count()?))?
                );
                if let Some(stride) = field.c.as_ref().and_then(|c| c.stride.as_deref()) {
                    let item = self.raw(&c_abi::value(self.model, item, Place::Field)?)?;
                    let _ = writeln!(out, "        raw.{} = (uint)sizeof({item});", names::escape(stride));
                }
            }
            TypeRef::Bytes => {
                let _ = writeln!(out, "        raw.{member} = scope.Bytes({value}, out raw.{});", count()?);
            }
            TypeRef::Json if options => {
                let _ = writeln!(out, "        raw.{member} = scope.OptionalJson({value});");
            }
            ty => {
                let _ = writeln!(out, "        raw.{member} = {};", self.encode(ty, value, Place::Field)?);
            }
        }
        Ok(out)
    }

    /// Whether `def`'s presence mask is 64 bits wide.
    fn api_fields_wide(def: &TypeDef) -> bool {
        let (TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) = &def.kind else { return false };
        fields.iter().filter_map(|field| field.bit.get()).any(|bit| bit >= 32)
    }

    /// The C pointer to the items of .NET list `value` of `item`s, whose
    /// count goes to `count`.
    fn list_encode(&self, item: &TypeRef, value: &str, count: &str) -> Result<String, String> {
        let encode = self.encode(item, "item", Place::Field)?;
        Ok(format!("scope.List({value}, static (scope, item) => {encode}, out {count})"))
    }

    /// The C value of .NET `value` of `ty`, as one C member at `place`.
    pub(super) fn encode(&self, ty: &TypeRef, value: &str, place: Place) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::WebObject => value.to_owned(),
            TypeRef::NativePointer => format!("(void*){value}"),
            TypeRef::String => format!("scope.Utf8({value})"),
            TypeRef::Json => format!("scope.Json({value})"),
            TypeRef::ErrorKind => format!("Errors.StatusOf({value})"),
            TypeRef::Wake => format!("scope.Wake({value})"),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Flags { .. } => value.to_owned(),
                    TypeKind::Newtype { inner } => self.encode(inner, &format!("{value}.Value"), place)?,
                    TypeKind::Object { .. } => format!("scope.Object({value}.Handle)"),
                    TypeKind::Record { .. }
                    | TypeKind::Options { .. }
                    | TypeKind::Union { .. }
                    | TypeKind::Registration { .. } => {
                        if !self.codec(id, Way::Encode) {
                            return Err(format!("no encoding of `{id}`"));
                        }
                        let encoded = format!("Codec.Encode(scope, {value})");
                        if matches!(c_abi::value(self.model, ty, place)?, CType::Pointer { .. }) {
                            format!("scope.Pointer({encoded})")
                        } else {
                            encoded
                        }
                    }
                    TypeKind::Callback { .. } => return Err(format!("no single C member for callback `{id}`")),
                }
            }
            TypeRef::Optional(inner) => {
                if c_abi::holds_none(self.model, inner)? || place == Place::Field && !self.pointer_optional(inner)? {
                    match &**inner {
                        TypeRef::String => format!("scope.Utf8({value})"),
                        TypeRef::Json => format!("scope.OptionalJson({value})"),
                        TypeRef::ErrorKind => format!("Errors.StatusOf({value})"),
                        TypeRef::NativePointer => format!("(void*)({value} ?? 0)"),
                        TypeRef::NativeId(_) | TypeRef::WebObject => format!("{value} ?? 0"),
                        TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                            TypeKind::Object { .. } => format!("scope.Object({value}?.Handle)"),
                            TypeKind::Newtype { inner: newtype } if c_abi::holds_none(self.model, newtype)? => {
                                match newtype {
                                    TypeRef::NativePointer => format!("(void*)({value}?.Value ?? 0)"),
                                    _ => format!("{value}?.Value ?? 0"),
                                }
                            }
                            TypeKind::Registration { .. } => self.optional_pointer(inner, value)?,
                            _ => return Err(format!("no C form for an optional `{id}` without a bit")),
                        },
                        other => return Err(format!("no C form for an optional {other:?} without a bit")),
                    }
                } else {
                    self.optional_pointer(inner, value)?
                }
            }
            other => return Err(format!("no single C member for {other:?}")),
        })
    }

    /// Whether an optional `inner` field is a pointer, null for none: a
    /// registration.
    fn pointer_optional(&self, inner: &TypeRef) -> Result<bool, String> {
        Ok(matches!(inner, TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. })))
    }

    /// A pointer to the C value of optional `value` of `inner`, or null.
    fn optional_pointer(&self, inner: &TypeRef, value: &str) -> Result<String, String> {
        // The pointer is to the struct itself, which a registration's field
        // would point to already.
        let encode = match inner {
            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Registration { .. }) => {
                "Codec.Encode(scope, value)".to_owned()
            }
            inner => self.encode(inner, "value", Place::Field)?,
        };
        let method = if self.value_type(inner) { "OptionalValue" } else { "Optional" };
        Ok(format!("scope.{method}({value}, static (scope, value) => {encode})"))
    }

    /// `Codec.Decode` of record or options `def`.
    fn record_decode(&self, def: &TypeDef, fields: &[Field]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut values = Vec::new();
        for field in fields {
            values.push((field.name.clone(), self.field_decode(def, field, "raw")?));
        }
        let construct = Self::construct(def, &values, 8);
        Ok(format!(
            "    /// <summary>The .NET value of <paramref name=\"raw\"/>.</summary>\n    internal static {name} Decode({} raw) =>\n        {construct};\n",
            def.c.name
        ))
    }

    /// The .NET value of `field` of C struct `raw`.
    pub(super) fn field_decode(&self, def: &TypeDef, field: &Field, raw: &str) -> Result<String, String> {
        let member = format!("{raw}.{}", names::escape(&field.name));
        let count = || {
            field
                .c
                .as_ref()
                .and_then(|c| c.count.as_deref())
                .map(|count| format!("{raw}.{}", names::escape(count)))
                .ok_or_else(|| format!("`{}.{}` has no C count", def.id, field.name))
        };
        let stride =
            field.c.as_ref().and_then(|c| c.stride.as_deref()).map(|stride| format!("{raw}.{}", names::escape(stride)));
        if let (Some(bit), TypeRef::Optional(inner)) = (field.bit.get(), &field.ty) {
            let mask = if Self::api_fields_wide(def) { "1UL" } else { "1U" };
            let value = match &**inner {
                TypeRef::List(item) => self.list_decode(item, &member, &count()?, stride.as_deref())?,
                TypeRef::Bytes => format!("Lists.Bytes({member}, {})", count()?),
                inner => self.decode(inner, &member)?,
            };
            return Ok(format!("({raw}.fields & ({mask} << {bit})) != 0 ? {value} : null"));
        }
        match &field.ty {
            TypeRef::List(item) if field.capacity.is_some() => {
                let (raw_item, item_ty) = self.list_types(item)?;
                let decode = self.decode(item, "item")?;
                Ok(format!("Lists.Fixed<{raw_item}, {item_ty}>({member}, {}, static item => {decode})", count()?))
            }
            TypeRef::List(item) => self.list_decode(item, &member, &count()?, stride.as_deref()),
            TypeRef::Bytes => Ok(format!("Lists.Bytes({member}, {})", count()?)),
            ty => self.decode(ty, &member),
        }
    }

    /// The C# types of a list's C items and .NET items.
    fn list_types(&self, item: &TypeRef) -> Result<(String, String), String> {
        let raw = self.raw(&c_abi::value(self.model, item, Place::Field)?)?;
        if raw.ends_with('*') {
            return Err(format!("no .NET form for a list of pointers, as of {item:?}"));
        }
        Ok((raw, self.cs(item)?))
    }

    /// The .NET list of the C list at `items`, of `count` items each
    /// `stride` bytes apart, or their C size.
    pub(super) fn list_decode(
        &self,
        item: &TypeRef,
        items: &str,
        count: &str,
        stride: Option<&str>,
    ) -> Result<String, String> {
        let (raw, ty) = self.list_types(item)?;
        let decode = self.decode(item, "item")?;
        Ok(match stride {
            Some(stride) => format!("Lists.Decode<{raw}, {ty}>({items}, {count}, {stride}, static item => {decode})"),
            None => format!("Lists.Decode<{raw}, {ty}>({items}, {count}, static item => {decode})"),
        })
    }

    /// The .NET value of C `value` of `ty`, which the library lends.
    pub(super) fn decode(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::WebObject => value.to_owned(),
            TypeRef::NativePointer => format!("(nint){value}"),
            TypeRef::String => format!("Text.Decode({value})"),
            TypeRef::Json => format!("Text.Json({value})"),
            TypeRef::ErrorKind => format!("Errors.KindOf({value}) ?? ErrorKind.Failed"),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } | TypeKind::Flags { .. } => value.to_owned(),
                    TypeKind::Newtype { inner } => format!("new {}({})", names::ty(id), self.decode(inner, value)?),
                    TypeKind::Object { .. } => {
                        format!("Objects.Lent({value}, static handle => new {}(handle))", names::ty(id))
                    }
                    TypeKind::Record { .. } | TypeKind::Options { .. } | TypeKind::Union { .. } => {
                        if !self.codec(id, Way::Decode) {
                            return Err(format!("no decoding of `{id}`"));
                        }
                        format!("Codec.Decode({value})")
                    }
                    _ => return Err(format!("no decoding of `{id}`")),
                }
            }
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String => format!("Text.DecodeOptional({value})"),
                TypeRef::Json => format!("Text.Json({value})"),
                TypeRef::ErrorKind => format!("Errors.KindOf({value})"),
                TypeRef::NativePointer => format!("{value} == null ? null : (nint){value}"),
                TypeRef::NativeId(_) | TypeRef::WebObject => format!("{value} == 0 ? null : {value}"),
                TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                    TypeKind::Object { .. } => {
                        format!("Objects.OptionalLent({value}, static handle => new {}(handle))", names::ty(id))
                    }
                    TypeKind::Newtype { inner: newtype } if c_abi::holds_none(self.model, newtype)? => {
                        let empty = if matches!(newtype, TypeRef::NativePointer) { "null" } else { "0" };
                        format!("{value} == {empty} ? null : {}", self.decode(&TypeRef::Ref(id.clone()), value)?)
                    }
                    _ => return Err(format!("no decoding of an optional `{id}` without a bit")),
                },
                other => return Err(format!("no decoding of an optional {other:?} without a bit")),
            },
            other => return Err(format!("no decoding of {other:?}")),
        })
    }

    /// The expression that makes record or options `def` of `values`, by
    /// field name, at `indent` for a long one.
    pub(super) fn construct(def: &TypeDef, values: &[(String, String)], indent: usize) -> String {
        let name = names::ty(&def.id);
        let pad = " ".repeat(indent);
        let shape = Self::shape(def);
        let parts: Vec<String> = values
            .iter()
            .map(|(field, value)| match shape {
                Shape::Positional => value.clone(),
                Shape::Properties => format!("{} = {value}", Self::member(def, field)),
            })
            .collect();
        match shape {
            Shape::Positional | Shape::Properties if parts.is_empty() => format!("new {name}()"),
            Shape::Positional => {
                let line = format!("new {name}({})", parts.join(", "));
                if line.len() + indent <= 100 {
                    line
                } else {
                    format!("new {name}(\n{pad}    {})", parts.join(&format!(",\n{pad}    ")))
                }
            }
            Shape::Properties => {
                format!("new {name}\n{pad}{{\n{pad}    {},\n{pad}}}", parts.join(&format!(",\n{pad}    ")))
            }
        }
    }

    fn union_encode(&self, def: &TypeDef, variants: &[Variant]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let sized = matches!(def.kind, TypeKind::Union { sized: true, .. });
        let mut body = String::from("        switch (value)\n        {\n");
        for variant in variants {
            let nested = Self::variant_name(def, variant);
            match &variant.payload {
                Some(payload) => {
                    let encode = self.encode(payload, "variant.Value", Place::Field)?;
                    let _ = write!(
                        body,
                        "            case {name}.{nested} variant:\n                raw.kind = {};\n                raw.data.{} = {encode};\n                break;\n",
                        variant.value,
                        names::escape(&variant.name)
                    );
                }
                None => {
                    let _ = write!(
                        body,
                        "            case {name}.{nested}:\n                raw.kind = {};\n                break;\n",
                        variant.value
                    );
                }
            }
        }
        body.push_str("            default:\n                throw new ArgumentException(\"The value is of no kind that the binding knows.\", nameof(value));\n        }\n");
        Ok(encoder(&name, &def.c.name, sized, &body))
    }

    fn union_decode(&self, def: &TypeDef, variants: &[Variant]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut arms = String::new();
        for variant in variants {
            let nested = Self::variant_name(def, variant);
            let value = match &variant.payload {
                Some(payload) => {
                    format!(
                        "new {name}.{nested}({})",
                        self.decode(payload, &format!("raw.data.{}", names::escape(&variant.name)))?
                    )
                }
                None => format!("new {name}.{nested}()"),
            };
            let _ = writeln!(arms, "            {} => {value},", variant.value);
        }
        let what = super::words(&def.id);
        Ok(format!(
            "    /// <summary>The .NET value of <paramref name=\"raw\"/>.</summary>\n    /// <exception cref=\"FailedException\">When the library gave a kind that the binding doesn't know.</exception>\n    internal static {name} Decode({} raw) =>\n        raw.kind switch\n        {{\n{arms}            _ => throw new FailedException($\"The library gave a {what} of kind {{raw.kind}}, which the binding doesn't know.\"),\n        }};\n",
            def.c.name
        ))
    }

    /// `Codec.Encode` of a synchronous callback's registration `def`.
    fn registration_encode(&self, def: &TypeDef, callback: &str, fields: &[Field]) -> Result<String, String> {
        let name = names::ty(&def.id);
        let callback_def = self.model.ty(callback)?;
        let rules = c_abi::rules_fields(self.model, callback)?;
        let mut body = format!(
            "        if (value.Callback is not null)\n        {{\n            raw.callback = &Trampolines.{};\n            raw.user_data = scope.UserData(value.Callback);\n            raw.release_user_data = &UserData.Release;\n        }}\n",
            callback_def.c.name
        );
        if !rules.is_empty() {
            body.push_str("        else\n        {\n");
            for field in &rules {
                let value = format!("value.{}", Self::member(def, &field.name));
                for line in self.field_encode(def, field, &value, true)?.lines() {
                    let _ = writeln!(body, "    {line}");
                }
            }
            body.push_str("        }\n");
        }
        for field in fields {
            let value = format!("value.{}", Self::member(def, &field.name));
            body.push_str(&self.field_encode(def, field, &value, true)?);
        }
        Ok(encoder(&name, &def.c.name, true, &body))
    }

    /// The `[UnmanagedCallersOnly]` trampoline of callback `def`, which the
    /// library calls with its user data.
    fn trampoline(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Callback { params, returns, synchronous, stream, .. } = &def.kind else {
            return Err(format!("`{}` is no callback", def.id));
        };
        let c_params = c_abi::callback_params(self.model, params)?;
        let out = c_abi::callback_out(self.model, def)?;
        let returns_status = c_abi::callback_returns_status(def);
        let mut declared = Vec::new();
        for member in c_params.iter().chain(out.iter()) {
            declared.push(format!("{} {}", self.raw(&member.ty)?, names::camel(&member.name)));
        }
        // The .NET values of the callback's parameters.
        let mut values = Vec::new();
        // The objects that a stream's call gives, which the trampoline owns
        // before it reads anything else, and disposes if reading fails, so
        // that their library gets its default answer.
        let mut owned = Vec::new();
        for param in params {
            let name = names::camel(&param.name);
            let value = match &param.ty {
                TypeRef::List(item) => match &**item {
                    TypeRef::Ref(id) if self.model.ty(id)?.c.list.is_some() => self.list_decode(
                        item,
                        &format!("{name}->items"),
                        &format!("{name}->count"),
                        Some(&format!("{name}->item_size")),
                    )?,
                    _ => {
                        let count = param
                            .c_count
                            .as_deref()
                            .ok_or_else(|| format!("`{}.{}` has no C count", def.id, param.name))?;
                        self.list_decode(item, &name, &names::camel(count), None)?
                    }
                },
                TypeRef::Bytes => {
                    let count = param
                        .c_count
                        .as_deref()
                        .ok_or_else(|| format!("`{}.{}` has no C count", def.id, param.name))?;
                    format!("Lists.Bytes({name}, {})", names::camel(count))
                }
                TypeRef::Ref(id)
                    if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. })
                        && param.pass == mln_ffi_model::schema::Pass::Owned =>
                {
                    let class = names::ty(id);
                    let own = format!("Objects.Own({name}, static handle => new {class}(handle))");
                    if stream.is_some() {
                        let local = format!("owned{}", names::ty(&param.name));
                        owned.push((local.clone(), class, own));
                        local
                    } else {
                        own
                    }
                }
                ty => {
                    // A value that C passes by pointer, as it does a sized
                    // record, or an optional one, null for none.
                    let pointer = matches!(c_abi::value(self.model, ty, Place::CallbackParam)?, CType::Pointer { .. });
                    match ty {
                        TypeRef::NativePointer => self.decode(ty, &name)?,
                        TypeRef::Optional(inner) if pointer && !c_abi::holds_none(self.model, inner)? => {
                            format!("{name} == null ? null : {}", self.decode(inner, &format!("*{name}"))?)
                        }
                        _ if pointer => self.decode(ty, &format!("*{name}"))?,
                        _ => self.decode(ty, &name)?,
                    }
                }
            };
            values.push((param.name.clone(), value));
        }
        let failed = if returns_status { " -5" } else { "" };
        let mut body = String::new();
        let mut declarations = String::new();
        let mut on_failure = String::new();
        for (local, class, own) in &owned {
            let _ = writeln!(declarations, "        {class}? {local} = null;");
            let _ = writeln!(body, "            {local} = {own};");
            let _ = writeln!(on_failure, "            {local}?.Dispose();");
        }
        if let Some(stream) = stream {
            let item_def = self.model.ty(&stream.item)?;
            let item = names::ty(&stream.item);
            let _ = writeln!(body, "            var stream = UserData.Get<EventStream<{item}>.Sink>(userData);");
            if stream.batch {
                let (_, list) = values.first().ok_or_else(|| format!("`{}` streams a batch without a list", def.id))?;
                let _ = writeln!(
                    body,
                    "            foreach ({item} item in {list})\n            {{\n                stream.Write(item);\n            }}"
                );
            } else {
                let construct = Self::construct(item_def, &values, 12);
                let _ = writeln!(body, "            stream.Write({construct});");
                for (local, ..) in &owned {
                    let _ = writeln!(body, "            {local} = null;");
                }
            }
        } else if *synchronous {
            let callback = names::ty(&def.id);
            let args: Vec<&str> = values.iter().map(|(_, value)| value.as_str()).collect();
            let call = format!("UserData.Get<{callback}>(userData)({})", args.join(", "));
            match (returns, &out) {
                (Some(ty), Some(out)) if out.name == "out_response" => {
                    body.push_str(&self.answer(def, ty, &call, &names::camel(&out.name))?);
                }
                (Some(ty), Some(out)) => {
                    let _ = writeln!(body, "            var result = {call};");
                    let encoded = self.encode(ty, "result", Place::Field)?;
                    if encoded.contains("scope") {
                        let _ = writeln!(body, "            using var scope = new NativeScope();");
                    }
                    let _ =
                        writeln!(body, "            *{} = {encoded};\n            return 0;", names::camel(&out.name));
                }
                _ if returns_status => {
                    let _ = writeln!(body, "            {call};\n            return 0;");
                }
                _ => {
                    let _ = writeln!(body, "            {call};");
                }
            }
        } else {
            return Err(format!("`{}` is called later without a stream", def.id));
        }
        let returns = if returns_status { "int" } else { "void" };
        let report_return = if returns_status { "            return -5;\n" } else { "" };
        if !declarations.is_empty() {
            declarations.push('\n');
        }
        Ok(format!(
            "    /// <summary>Calls <c>{}</c>'s target.</summary>\n    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]\n    internal static {returns} {}({})\n    {{\n        if (Library.Exiting)\n        {{\n            return{failed};\n        }}\n\n{declarations}        try\n        {{\n{body}        }}\n        catch (Exception exception)\n        {{\n{on_failure}            Callbacks.Report(exception);\n{report_return}        }}\n    }}\n",
            def.c.name,
            def.c.name,
            declared.join(", ")
        ))
    }

    /// The statements that answer synchronous callback `def` through its
    /// response `out` with `call`'s result of `ty`: each item of a list
    /// pushed, or the value set, as C copies them.
    fn answer(&self, def: &TypeDef, ty: &TypeRef, call: &str, out: &str) -> Result<String, String> {
        let (function, _, answering) = c_abi::response_function(self.model, def)?;
        let mut body = format!(
            "            var result = {call};\n            using var scope = new NativeScope();\n            mln_diagnostic diagnostic;\n            Diagnostics.Prepare(&diagnostic);\n"
        );
        match answering {
            c_abi::Answering::Push => {
                let TypeRef::List(item) = ty else { return Err(format!("`{}` pushes no list", def.id)) };
                let encode = self.encode(item, "item", Place::Field)?;
                let _ = write!(
                    body,
                    "            foreach (var item in result)\n            {{\n                var raw = {encode};\n                int status = NativeMethods.{function}({out}, &raw, &diagnostic);\n                if (status != 0)\n                {{\n                    return status;\n                }}\n            }}\n\n            return 0;\n"
                );
            }
            c_abi::Answering::Set => {
                let encode = self.encode(ty, "result", Place::Param)?;
                let _ = writeln!(body, "            return NativeMethods.{function}({out}, {encode}, &diagnostic);");
            }
        }
        Ok(body)
    }
}

/// `Codec.Encode` of .NET type `name` into C struct `raw`, of statements
/// `body`, which set the members of `raw`.
fn encoder(name: &str, raw: &str, sized: bool, body: &str) -> String {
    let init = if sized { format!("new {raw} {{ size = (uint)sizeof({raw}) }}") } else { format!("default({raw})") };
    let mut source = format!(
        "    /// <summary>The C value of <paramref name=\"value\"/>, in <paramref name=\"scope\"/>'s memory.</summary>\n    internal static {raw} Encode(NativeScope scope, {name} value)\n    {{\n"
    );
    if body.is_empty() {
        let _ = writeln!(source, "        return {init};\n    }}");
        return source;
    }
    let _ = write!(source, "        var raw = {init};\n{body}        return raw;\n    }}\n");
    source
}

/// `ty` with each type of `nested`, which a union's nested records would
/// hide, qualified with the namespace.
fn qualified(ty: &str, nested: &[String]) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if nested.contains(word) {
            out.push_str("MapLibre.Native.");
        }
        out.push_str(word);
        word.clear();
    };
    for ch in ty.chars() {
        if ch.is_alphanumeric() || ch == '_' || ch == '.' {
            word.push(ch);
        } else {
            flush(&mut word, &mut out);
            out.push(ch);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// `text` with XML's special characters escaped.
fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_names_are_qualified_where_a_union_hides_them() {
        let nested = ["Metal".to_owned(), "Offscreen".to_owned()];
        assert_eq!(qualified("IReadOnlyList<Metal>?", &nested), "IReadOnlyList<MapLibre.Native.Metal>?");
        assert_eq!(qualified("MetalTarget", &nested), "MetalTarget");
    }
}
