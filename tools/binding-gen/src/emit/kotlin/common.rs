//! The common Kotlin: the public API, in a file of each module, the errors
//! and `NativeApi`, the `expect` declarations that each backend implements.

use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c;
use mln_ffi_model::schema::{
    Doc, ErrorKind, Field, Function, Overflow, Pass, Phases, Prim, Role, TypeDef, TypeKind, TypeRef,
};

use super::docs::{self, Extra};
use super::{Emitter, HEADER, PACKAGE, PACKAGE_DIR, names, wrap};
use crate::Output;
use crate::emit::text::error_bases;

/// A parameter of a public function.
pub(super) struct Param {
    pub(super) name: String,
    pub(super) ty: String,
    pub(super) default: Option<String>,
}

impl Param {
    fn declare(&self) -> String {
        match &self.default {
            Some(default) => format!("{}: {} = {default}", self.name, self.ty),
            None => format!("{}: {}", self.name, self.ty),
        }
    }
}

/// How a function's result reaches its caller in Kotlin.
#[derive(Clone, Copy)]
pub(super) enum Shape<'f> {
    /// What the call returns.
    Value,
    /// A suspension that the completion ends, with its value.
    Completion(Option<&'f TypeRef>),
    /// An object, which the suspension returns once it's ready.
    Started(&'f TypeRef),
    /// The flow of a stream callback's items, which registration
    /// `registration` of parameter `param` starts.
    Stream { param: &'f str, registration: &'f str, callback: &'f str },
}

/// `kind`'s entry of `ErrorKind`: `InvalidArgument` is `INVALID_ARGUMENT`.
pub(super) fn kind_entry(name: &str) -> String {
    let mut out = String::new();
    for (index, char) in name.chars().enumerate() {
        if char.is_ascii_uppercase() && index > 0 {
            out.push('_');
        }
        out.push(char.to_ascii_uppercase());
    }
    out
}

/// A literal of `prim` of `value`.
fn literal(prim: Prim, value: i128) -> String {
    match prim {
        Prim::U8 | Prim::U16 | Prim::U32 => format!("{value}u"),
        Prim::U64 | Prim::Usize => format!("{value}uL"),
        Prim::I64 => format!("{value}L"),
        Prim::F32 => format!("{value}f"),
        Prim::F64 => format!("{value}.0"),
        Prim::Bool => (value != 0).to_string(),
        Prim::I8 | Prim::I16 | Prim::I32 => value.to_string(),
    }
}

impl<'a> Emitter<'_, 'a> {
    /// The doc comment of `doc` with `extra` at `indent`.
    pub(super) fn doc(&self, doc: &Doc, extra: &Extra<'_>, indent: usize) -> String {
        docs::comment(self.model, self, doc, extra, indent)
    }

    /// The common source set's files: a file of each module, `Errors.kt`
    /// and `NativeApi.kt`.
    pub(super) fn common_files(&self) -> Result<Vec<Output>, String> {
        let dir = PathBuf::from("commonMain").join(PACKAGE_DIR);
        let mut outputs = vec![Output { path: dir.join("Errors.kt"), contents: errors() }];
        for module in &self.api().modules {
            let mut body = String::new();
            for def in self.api().types.iter().filter(|def| def.module == module.name) {
                if self.skipped_types.contains_key(&def.id) || !Self::declared(def) {
                    continue;
                }
                body.push('\n');
                body.push_str(&self.declaration(def)?);
            }
            if self.module_type(&module.name).is_none() && self.module_has_members(&module.name) {
                body.push('\n');
                let doc = self.doc(&module.doc, &Extra::default(), 0);
                let _ = writeln!(body, "{doc}public object {} {{", Self::module_class(&module.name));
                body.push_str(&self.module_members(&module.name, 4)?);
                body.push_str("}\n");
            }
            if body.is_empty() {
                continue;
            }
            let name = format!("{}.kt", Self::module_class(&module.name));
            outputs.push(Output { path: dir.join(name), contents: file(&body) });
        }
        outputs.push(Output { path: dir.join("NativeApi.kt"), contents: file(&self.expect_api()?) });
        Ok(outputs)
    }

    /// The declaration of type `def`.
    fn declaration(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let companion = self.companion(def)?;
        Ok(match &def.kind {
            TypeKind::Enum { values, .. } => {
                let mut out = self.doc(&def.doc, &Extra::default(), 0);
                let _ = writeln!(out, "public enum class {name}(\n    internal val value: UInt,\n) {{");
                for value in values {
                    out.push_str(&self.doc(&value.doc, &Extra::default(), 4));
                    let _ = writeln!(out, "    {}({}u),", names::screaming(&value.name), value.value);
                }
                out.push_str("    ;\n");
                if let Some(companion) = companion {
                    let _ = write!(out, "\n{companion}");
                }
                out.push_str("}\n");
                out
            }
            TypeKind::Flags { repr, constants, .. } => {
                let (bits, suffix) = if repr.bits() == 64 { ("ULong", "uL") } else { ("UInt", "u") };
                let mut out = self.doc(&def.doc, &Extra::default(), 0);
                let _ = write!(
                    out,
                    "@JvmInline\npublic value class {name}(\n    /** The set's bits. */\n    public val bits: {bits},\n) {{\n    /** The bits of both sets. */\n    public operator fun plus(other: {name}): {name} = {name}(bits or other.bits)\n\n    /** The bits of this set that `other` lacks. */\n    public operator fun minus(other: {name}): {name} = {name}(bits and other.bits.inv())\n\n    /** Whether the set holds every bit of `other`. */\n    public operator fun contains(other: {name}): Boolean = (bits and other.bits) == other.bits\n\n    public companion object {{\n"
                );
                let mut first = true;
                let mut entry = |out: &mut String, doc: String, line: String| {
                    if !first {
                        out.push('\n');
                    }
                    first = false;
                    out.push_str(&doc);
                    out.push_str(&line);
                };
                if !constants.iter().any(|constant| constant.name == "none") {
                    entry(
                        &mut out,
                        "        /** No bits. */\n".to_owned(),
                        format!("        public val NONE: {name} = {name}(0{suffix})\n"),
                    );
                }
                for bit in self.model.flag_bits(def)? {
                    entry(
                        &mut out,
                        self.doc(bit.doc, &Extra::default(), 8),
                        format!(
                            "        public val {}: {name} = {name}(1{suffix} shl {})\n",
                            names::screaming(bit.name),
                            bit.bit
                        ),
                    );
                }
                for constant in constants {
                    let value = if constant.values.is_empty() {
                        format!("{name}(0{suffix})")
                    } else {
                        constant.values.iter().map(|value| names::screaming(value)).collect::<Vec<_>>().join(" + ")
                    };
                    entry(
                        &mut out,
                        self.doc(&constant.doc, &Extra::default(), 8),
                        format!("        public val {}: {name} = {value}\n", names::screaming(&constant.name)),
                    );
                }
                if let Some(members) = self.module_type(&def.module).filter(|ty| ty.id == def.id).map(|_| def) {
                    out.push_str(&self.module_members(&members.module, 8)?);
                }
                out.push_str("    }\n}\n");
                out
            }
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                let internal = matches!(def.kind, TypeKind::Options { .. }) && self.flattened(&def.id);
                let visibility = if internal { "internal" } else { "public" };
                let extra = Extra { property_docs: property_docs(fields), ..Extra::default() };
                let mut out = self.doc(&def.doc, &extra, 0);
                if fields.is_empty() {
                    let _ = writeln!(out, "{visibility} data object {name}");
                    return Ok(out);
                }
                let _ = writeln!(out, "{visibility} data class {name}(");
                for field in fields {
                    let ty = self.kt(&field.ty)?;
                    let field_name = names::camel(&field.name);
                    match self.field_default(def, &field.ty)? {
                        Some(default) => {
                            let _ = writeln!(out, "    val {field_name}: {ty} = {default},");
                        }
                        None => {
                            let _ = writeln!(out, "    val {field_name}: {ty},");
                        }
                    }
                }
                match companion {
                    Some(companion) => {
                        let _ = write!(out, ") {{\n{companion}}}\n");
                    }
                    None => out.push_str(")\n"),
                }
                out
            }
            TypeKind::Union { variants, .. } => {
                // The variants that take the name of a type of Kotlin's, which
                // a payload's type names in full.
                let shadowed: Vec<String> = variants
                    .iter()
                    .map(|variant| names::pascal(&variant.name))
                    .filter(|name| BUILTINS.iter().any(|(builtin, _)| builtin == name))
                    .collect();
                let mut out = self.doc(&def.doc, &Extra::default(), 0);
                let _ = writeln!(out, "public sealed interface {name} {{");
                for (index, variant) in variants.iter().enumerate() {
                    if index > 0 {
                        out.push('\n');
                    }
                    let extra = Extra { platforms: variant.platforms.as_deref(), ..Extra::default() };
                    out.push_str(&self.doc(&variant.doc, &extra, 4));
                    let variant_name = names::pascal(&variant.name);
                    match &variant.payload {
                        Some(payload) => {
                            let _ = writeln!(
                                out,
                                "    public data class {variant_name}(\n        val value: {},\n    ) : {name}",
                                qualified(&self.kt(payload)?, &shadowed)
                            );
                        }
                        None => {
                            let _ = writeln!(out, "    public data object {variant_name} : {name}");
                        }
                    }
                }
                if let Some(companion) = companion {
                    let _ = write!(out, "\n{companion}");
                }
                out.push_str("}\n");
                out
            }
            TypeKind::Newtype { inner } => {
                let mut out = self.doc(&def.doc, &Extra::default(), 0);
                let _ = write!(
                    out,
                    "@JvmInline\npublic value class {name}(\n    /** The value that the type names. */\n    public val value: {},\n)",
                    self.kt(inner)?
                );
                match companion {
                    Some(companion) => {
                        let _ = write!(out, " {{\n{companion}}}\n");
                    }
                    None => out.push('\n'),
                }
                out
            }
            TypeKind::Callback { method, method_doc, params, returns, .. } => {
                let mut out = self.doc(&def.doc, &Extra::default(), 0);
                let mut declared = Vec::new();
                for param in params {
                    declared.push(format!("{}: {}", names::camel(&param.name), self.kt(&param.ty)?));
                }
                let returns = match returns {
                    Some(returns) => self.kt(returns)?,
                    None => "Unit".to_owned(),
                };
                let extra =
                    Extra { params: params.iter().map(|param| param.name.as_str()).collect(), ..Extra::default() };
                let _ = writeln!(out, "public fun interface {name} {{");
                out.push_str(&self.doc(method_doc, &extra, 4));
                let head = format!("    public fun {}(", names::camel(method));
                let _ = writeln!(out, "{}", wrap(&head, &declared, &format!("): {returns}"), 4));
                if let Some(companion) = companion {
                    let _ = write!(out, "\n{companion}");
                }
                out.push_str("}\n");
                out
            }
            TypeKind::Object { .. } => self.object(def)?,
            TypeKind::Registration { .. } => String::new(),
        })
    }

    /// The companion object of `def` that holds its module's members, if
    /// `def` is its module's type and the module has some.
    fn companion(&self, def: &TypeDef) -> Result<Option<String>, String> {
        if self.module_type(&def.module).is_none_or(|ty| ty.id != def.id) || !self.module_has_members(&def.module) {
            return Ok(None);
        }
        if matches!(def.kind, TypeKind::Flags { .. }) {
            return Ok(None);
        }
        Ok(Some(format!("    public companion object {{\n{}    }}\n", self.module_members(&def.module, 8)?)))
    }

    /// The constants and free functions of `module`, at `indent`.
    fn module_members(&self, module: &str, indent: usize) -> Result<String, String> {
        let pad = " ".repeat(indent);
        let mut out = String::new();
        for constant in self.api().constants.iter().filter(|constant| constant.module == module) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&self.doc(&constant.doc, &Extra::default(), indent));
            let _ = writeln!(
                out,
                "{pad}public const val {}: {} = {}",
                names::screaming(&constant.id),
                super::prim(constant.ty),
                literal(constant.ty, constant.value)
            );
        }
        for function in self.api().functions.iter().filter(|function| {
            function.module == module && function.owner.is_none() && !self.skipped_functions.contains_key(&function.id)
        }) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&self.public_function(function, indent)?);
        }
        Ok(out)
    }

    /// The class of object `def`, with its constructors, methods and
    /// teardown.
    fn object(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Object { phases } = &def.kind else { return Err(format!("`{}` is no object", def.id)) };
        let name = names::ty(&def.id);
        let closeable = *phases == Phases::Two || def.c.release.is_some();
        let mut out = self.doc(&def.doc, &Extra::default(), 0);
        let supertype = if closeable { " : AutoCloseable" } else { "" };
        let _ = write!(
            out,
            "public class {name} internal constructor(\n    internal val handle: ObjectHandle,\n){supertype} {{\n    init {{\n        handle.bind(this)\n    }}\n"
        );
        let functions: Vec<&Function> = self
            .api()
            .functions
            .iter()
            .filter(|function| {
                function.owner.as_deref() == Some(def.id.as_str()) && !self.skipped_functions.contains_key(&function.id)
            })
            .collect();
        let mut companion = Vec::new();
        for function in &functions {
            let text = self.public_function(function, 4)?;
            if function.role == Role::Constructor && !self.sole_constructor(function) {
                companion.push(self.public_function(function, 8)?);
            } else {
                out.push('\n');
                out.push_str(&text);
            }
        }
        if *phases == Phases::Two {
            let dispose = functions.iter().find(|function| function.role == Role::Dispose);
            if dispose.is_some() {
                out.push_str(
                    "\n    /** Disposes the object, as [dispose] does, which [use] calls. */\n    override fun close(): Unit = dispose()\n",
                );
            } else {
                return Err(format!("`{}` has two phases and no dispose", def.id));
            }
        } else if let Some(release) = &def.c.release {
            let _ = write!(
                out,
                "\n    /** Releases the object, which [use] calls. */\n    override fun close(): Unit = NativeApi.{}(this)\n",
                Self::release_name(release)
            );
        }
        if self.module_type(&def.module).is_some_and(|ty| ty.id == def.id) && self.module_has_members(&def.module) {
            companion.push(self.module_members(&def.module, 8)?);
        }
        if !companion.is_empty() {
            let _ = write!(out, "\n    public companion object {{\n{}    }}\n", companion.join("\n"));
        }
        out.push_str("}\n");
        Ok(out)
    }

    /// The name in `NativeApi` of a single-phase object's C release
    /// `release`, such as `registryRelease`.
    pub(super) fn release_name(release: &str) -> String {
        names::camel(release.strip_prefix("mln_").unwrap_or(release)).trim_matches('`').to_owned()
    }

    /// How `function`'s result reaches its caller.
    pub(super) fn shape<'f>(&self, function: &'f Function) -> Result<Shape<'f>, String>
    where
        'a: 'f,
    {
        if function.stream_name.is_some() {
            for param in &function.params {
                if let TypeRef::Ref(id) = &param.ty
                    && let TypeKind::Registration { callback, .. } = &self.model.ty(id)?.kind
                    && matches!(self.model.ty(callback)?.kind, TypeKind::Callback { synchronous: false, .. })
                {
                    return Ok(Shape::Stream { param: &param.name, registration: id, callback });
                }
            }
            return Err(format!("`{}` names a stream and registers no stream callback", function.id));
        }
        Ok(match &function.result {
            _ if function.role == Role::Dispose => Shape::Value,
            Some(TypeRef::Completion(value)) => Shape::Completion(value.as_deref()),
            Some(TypeRef::Started(object)) => Shape::Started(object),
            _ => Shape::Value,
        })
    }

    /// The stream of callback `callback`: its capacity, overflow and item.
    pub(super) fn stream(&self, callback: &str) -> Result<&mln_ffi_model::schema::Stream, String> {
        match &self.model.ty(callback)?.kind {
            TypeKind::Callback { stream: Some(stream), .. } => Ok(stream),
            _ => Err(format!("`{callback}` has no stream")),
        }
    }

    /// The parameters of `function` in Kotlin, as its public function
    /// declares them, with how each becomes `NativeApi`'s arguments.
    fn params(&self, function: &Function, shape: Shape<'_>) -> Result<(Vec<Param>, Vec<String>), String> {
        let mut params = Vec::new();
        let mut args = Vec::new();
        for param in &function.params {
            let name = names::camel(&param.name);
            if let Shape::Stream { param: stream, registration, .. } = shape
                && stream == param.name
            {
                let def = self.model.ty(registration)?;
                let TypeKind::Registration { fields, .. } = &def.kind else { continue };
                for field in fields {
                    let field_name = names::camel(&field.name);
                    let default = self.field_default(&options_like(def), &field.ty)?;
                    params.push(Param { name: field_name.clone(), ty: self.kt(&field.ty)?, default });
                    args.push(field_name);
                }
                continue;
            }
            if let TypeRef::Ref(id) = &param.ty
                && self.flattened(id)
            {
                let def = self.model.ty(id)?;
                let TypeKind::Options { fields, .. } = &def.kind else { continue };
                let mut fields_args = Vec::new();
                for field in fields {
                    let field_name = names::camel(&field.name);
                    let default = self.field_default(def, &field.ty)?;
                    params.push(Param { name: field_name.clone(), ty: self.kt(&field.ty)?, default });
                    fields_args.push(format!("{field_name} = {field_name}"));
                }
                if fields_args.is_empty() {
                    args.push(names::ty(id));
                } else {
                    args.push(wrap(&format!("{}(", names::ty(id)), &fields_args, ")", 8));
                }
                continue;
            }
            let ty = self.kt(&param.ty)?;
            let default = match &param.ty {
                TypeRef::Optional(inner) if **inner == TypeRef::Json => Some("JsonNull".to_owned()),
                TypeRef::Optional(_) => Some("null".to_owned()),
                TypeRef::Ref(id) if self.defaults(id)? => {
                    self.field_default(&options_like(self.model.ty(id)?), &param.ty)?
                }
                _ => None,
            };
            params.push(Param { name: name.clone(), ty, default });
            args.push(name);
        }
        let mut seen = std::collections::BTreeSet::new();
        for param in &params {
            if !seen.insert(param.name.as_str()) || ["completion", "sink", "handle"].contains(&param.name.as_str()) {
                return Err(format!("`{}` would have two parameters named `{}`", function.id, param.name));
            }
        }
        Ok((params, args))
    }

    /// The Kotlin type that `function` returns.
    fn returns(&self, function: &Function, shape: Shape<'_>) -> Result<String, String> {
        Ok(match shape {
            Shape::Stream { callback, .. } => {
                format!("Flow<{}>", names::ty(&self.stream(callback)?.item))
            }
            Shape::Completion(None) => "Unit".to_owned(),
            Shape::Completion(Some(value)) => self.kt(value)?,
            Shape::Started(object) => self.kt(object)?,
            Shape::Value if function.role == Role::Constructor => match &function.owner {
                Some(owner) => names::ty(owner),
                None => return Err(format!("`{}` constructs no object", function.id)),
            },
            Shape::Value => match &function.result {
                Some(result) if function.role != Role::Dispose => self.kt(result)?,
                _ => "Unit".to_owned(),
            },
        })
    }

    /// The doc comment of `function` at `indent`.
    fn function_doc(&self, function: &Function, shape: Shape<'_>, indent: usize) -> Result<String, String> {
        let mut notes = Vec::new();
        let mut param_docs = Vec::new();
        match shape {
            Shape::Completion(_) => notes.push(
                "The call suspends until the library completes it. Cancelling the coroutine ends the wait, not the call."
                    .to_owned(),
            ),
            Shape::Started(_) => notes.push(
                "The call suspends until the object is ready. Cancelling the coroutine, or a failure, disposes the \
                 object."
                    .to_owned(),
            ),
            Shape::Stream { registration, callback, .. } => {
                let stream = self.stream(callback)?;
                let overflow = match stream.overflow {
                    Overflow::DropOldest => "drops its oldest item for a new one".to_owned(),
                    Overflow::DropNewest => "drops the new item".to_owned(),
                    Overflow::Fail => "ends with a `StreamOverflowException`".to_owned(),
                };
                notes.push(format!(
                    "The flow is cold: collecting it registers the callback, which a later registration replaces, and \
                     the collection's end revokes it. It holds up to {} items until the collector takes them, and \
                     then {overflow}.",
                    stream.capacity
                ));
                if let TypeKind::Registration { fields, .. } = &self.model.ty(registration)?.kind {
                    param_docs.extend(fields.iter().map(|field| (field.name.clone(), &field.doc)));
                }
                if let TypeKind::Callback { method_doc, .. } = &self.model.ty(callback)?.kind
                    && !method_doc.summary.is_empty()
                {
                    notes.push(format!("Each item is a call: {}", method_doc.summary));
                }
            }
            Shape::Value => {}
        }
        for param in &function.params {
            if let TypeRef::Ref(id) = &param.ty
                && self.flattened(id)
                && let TypeKind::Options { fields, .. } = &self.model.ty(id)?.kind
            {
                param_docs.extend(fields.iter().map(|field| (field.name.clone(), &field.doc)));
            }
        }
        let consumed: Vec<String> = function
            .params
            .iter()
            .filter(|param| param.pass == Pass::Consumed)
            .map(|param| format!("`{}`", param.name))
            .collect();
        if !consumed.is_empty() {
            notes.push(format!(
                "The call takes {}, which needn't be closed after it succeeds.",
                crate::emit::text::join_and(&consumed)
            ));
        }
        if function.consumes || function.retires {
            notes.push("The call ends the object once it succeeds.".to_owned());
        }
        let documented: Vec<String> = param_docs.iter().map(|(name, _)| name.clone()).collect();
        let mut params: Vec<&str> = function.params.iter().map(|param| param.name.as_str()).collect();
        params.extend(documented.iter().map(String::as_str));
        let extra = Extra {
            errors: &function.errors,
            completion_errors: &function.completion_errors,
            notes,
            platforms: function.platforms.as_deref(),
            params,
            param_docs,
            property_docs: Vec::new(),
        };
        Ok(self.doc(&function.doc, &extra, indent))
    }

    /// The public Kotlin of `function` at `indent`: a member of its object
    /// or of its module's object, or its object's constructor.
    pub(super) fn public_function(&self, function: &Function, indent: usize) -> Result<String, String> {
        let shape = self.shape(function)?;
        let (params, mut args) = self.params(function, shape)?;
        let returns = self.returns(function, shape)?;
        let native = Self::native_name(function);
        if self.receiver(function)?.is_some() {
            args.insert(0, "this".to_owned());
        }
        let pad = " ".repeat(indent);
        let doc = self.function_doc(function, shape, indent)?;
        let declared: Vec<String> = params.iter().map(Param::declare).collect();
        let call = |args: &[String]| wrap(&format!("NativeApi.{native}("), args, ")", indent + 4);
        if self.sole_constructor(function) {
            let head = format!("{pad}public constructor(");
            let tail = format!(") : this({})", call(&args));
            return Ok(format!("{doc}{}\n", wrap(&head, &declared, &tail, indent)));
        }
        let name = Self::function_name(function);
        let suspend = matches!(shape, Shape::Completion(_) | Shape::Started(_));
        let head = format!("{pad}public {}fun {name}(", if suspend { "suspend " } else { "" });
        let body = match shape {
            Shape::Value if function.role == Role::Constructor => format!("{returns}({})", call(&args)),
            Shape::Value => call(&args),
            Shape::Completion(_) => {
                let mut args = args.clone();
                args.push("it".to_owned());
                format!("awaitCompletion {{ {} }}", call(&args))
            }
            Shape::Started(_) => {
                let mut args = args.clone();
                args.push("it".to_owned());
                format!("awaitStarted({{ {} }}) {{ {returns}(it) }}", call(&args))
            }
            Shape::Stream { registration, callback, .. } => {
                let stream = self.stream(callback)?;
                let overflow = match stream.overflow {
                    Overflow::DropOldest => "StreamOverflow.DROP_OLDEST",
                    Overflow::DropNewest => "StreamOverflow.DROP_NEWEST",
                    Overflow::Fail => "StreamOverflow.FAIL",
                };
                let mut register = args.clone();
                register.push("sink".to_owned());
                if matches!(function.result, Some(TypeRef::Completion(_))) {
                    register.push("sink.completion".to_owned());
                }
                let revoke = self.revocation(function, registration)?;
                let discard = self.discard(callback)?;
                format!(
                    "eventStream(\n{pad}        capacity = {},\n{pad}        overflow = {overflow},\n{pad}        discard = {discard},\n{pad}        revocation = {revoke},\n{pad}    ) {{ sink ->\n{pad}        {}\n{pad}    }}",
                    stream.capacity,
                    wrap(&format!("NativeApi.{native}("), &register, ")", indent + 8)
                )
            }
        };
        let signature = wrap(&head, &declared, &format!("): {returns} ="), indent);
        Ok(format!("{doc}{signature}\n{pad}    {body}\n"))
    }

    /// The revocation of a stream that `function` registers with
    /// `registration`: the key of the registration and the call that
    /// revokes it, or `null` for a registration that only its replacement
    /// ends.
    fn revocation(&self, function: &Function, registration: &str) -> Result<String, String> {
        let TypeKind::Registration { revoke: Some(revoke), .. } = &self.model.ty(registration)?.kind else {
            return Ok("null".to_owned());
        };
        let Some(revoker) = self.model.function(revoke) else {
            return Err(format!("`{registration}` names no revoke `{revoke}`"));
        };
        if self.skipped_functions.contains_key(revoke) {
            return Ok("null".to_owned());
        }
        let receiver = if self.receiver(function)?.is_some() { "this" } else { "null" };
        let mut args = Vec::new();
        if self.receiver(revoker)?.is_some() {
            args.push("this".to_owned());
        }
        if matches!(revoker.result, Some(TypeRef::Completion(_))) {
            args.push("IgnoredCompletion".to_owned());
        }
        Ok(format!(
            "Revocation(\"{revoke}\", {receiver}) {{ NativeApi.{}({}) }}",
            Self::native_name(revoker),
            args.join(", ")
        ))
    }

    /// What drops a stream item of callback `callback` that no one collects:
    /// a lambda that closes the objects that the call gave it, or `null`.
    fn discard(&self, callback: &str) -> Result<String, String> {
        let TypeKind::Callback { params, stream: Some(stream), .. } = &self.model.ty(callback)?.kind else {
            return Ok("null".to_owned());
        };
        if stream.batch {
            return Ok("null".to_owned());
        }
        let TypeKind::Record { fields, .. } = &self.model.ty(&stream.item)?.kind else {
            return Ok("null".to_owned());
        };
        let fields = fields
            .iter()
            .filter(|field| params.iter().any(|param| param.name == field.name && param.pass == Pass::Owned));
        let mut closes = Vec::new();
        for field in fields {
            let (inner, optional) = match &field.ty {
                TypeRef::Optional(inner) => (&**inner, true),
                ty => (ty, false),
            };
            if let TypeRef::Ref(id) = inner
                && let TypeKind::Object { phases } = &self.model.ty(id)?.kind
                && (*phases == Phases::Two || self.model.ty(id)?.c.release.is_some())
            {
                let question = if optional { "?" } else { "" };
                closes.push(format!("it.{}{question}.close()", names::camel(&field.name)));
            }
        }
        if closes.is_empty() {
            return Ok("null".to_owned());
        }
        Ok(format!("{{ {} }}", closes.join("; ")))
    }

    /// `NativeApi`'s declaration of `function`.
    pub(super) fn expect_function(&self, function: &Function) -> Result<String, String> {
        let (params, returns) = self.native_signature(function)?;
        Ok(wrap(&format!("    fun {}(", Self::native_name(function)), &params, &format!("){returns}"), 4))
    }

    /// The parameters and the return type (`""` or `": T"`) of `function`
    /// in `NativeApi`.
    pub(super) fn native_signature(&self, function: &Function) -> Result<(Vec<String>, String), String> {
        let shape = self.shape(function)?;
        let mut params = Vec::new();
        if let Some((name, ty)) = self.receiver(function)? {
            params.push(format!("{name}: {ty}"));
        }
        for param in &function.params {
            if let Shape::Stream { param: stream, registration, callback } = shape
                && stream == param.name
            {
                if let TypeKind::Registration { fields, .. } = &self.model.ty(registration)?.kind {
                    for field in fields {
                        params.push(format!("{}: {}", names::camel(&field.name), self.kt(&field.ty)?));
                    }
                }
                params.push(format!("sink: StreamSink<{}>", names::ty(&self.stream(callback)?.item)));
                continue;
            }
            params.push(format!("{}: {}", names::camel(&param.name), self.kt(&param.ty)?));
        }
        let returns = match shape {
            Shape::Completion(value) => {
                let value = match value {
                    Some(value) => self.kt(value)?,
                    None => "Unit".to_owned(),
                };
                params.push(format!("completion: Completion<{value}>"));
                String::new()
            }
            Shape::Started(_) => {
                params.push("completion: Completion<Unit>".to_owned());
                ": ObjectHandle".to_owned()
            }
            Shape::Stream { .. } => {
                if matches!(function.result, Some(TypeRef::Completion(_))) {
                    params.push("completion: Completion<Unit>".to_owned());
                }
                String::new()
            }
            Shape::Value if function.role == Role::Constructor => ": ObjectHandle".to_owned(),
            Shape::Value => match &function.result {
                Some(result) if function.role != Role::Dispose => format!(": {}", self.kt(result)?),
                _ => String::new(),
            },
        };
        Ok((params, returns))
    }

    /// `NativeApi`: the `expect` declaration of each function's call and
    /// each single-phase object's release.
    fn expect_api(&self) -> Result<String, String> {
        let mut out = String::from(
            "\n/**\n * The library's functions, which each backend calls in its own way: each takes and returns\n * the public API's values, and a call that completes later takes the completion that it ends.\n */\ninternal expect object NativeApi {\n",
        );
        let mut first = true;
        for function in &self.api().functions {
            if self.skipped_functions.contains_key(&function.id) {
                continue;
            }
            if !first {
                out.push('\n');
            }
            first = false;
            out.push_str(&self.expect_function(function)?);
            out.push('\n');
        }
        for def in self.single_phase_releases() {
            let release = def.c.release.as_deref().unwrap_or_default();
            let _ = write!(
                out,
                "\n    fun {}({}: {})\n",
                Self::release_name(release),
                names::camel(super::c_abi::receiver(def)?),
                names::ty(&def.id)
            );
        }
        out.push_str("}\n");
        Ok(out)
    }

    /// The single-phase objects that have a C release of their own.
    pub(super) fn single_phase_releases(&self) -> impl Iterator<Item = &TypeDef> {
        self.api()
            .types
            .iter()
            .filter(|def| matches!(def.kind, TypeKind::Object { phases: Phases::One }) && def.c.release.is_some())
    }
}

/// The types of Kotlin's that a payload's type may name, with their full
/// names.
const BUILTINS: &[(&str, &str)] = &[
    ("Boolean", "kotlin.Boolean"),
    ("Byte", "kotlin.Byte"),
    ("ByteArray", "kotlin.ByteArray"),
    ("Double", "kotlin.Double"),
    ("Float", "kotlin.Float"),
    ("Int", "kotlin.Int"),
    ("List", "kotlin.collections.List"),
    ("Long", "kotlin.Long"),
    ("Short", "kotlin.Short"),
    ("String", "kotlin.String"),
    ("UByte", "kotlin.UByte"),
    ("UInt", "kotlin.UInt"),
    ("ULong", "kotlin.ULong"),
    ("UShort", "kotlin.UShort"),
];

/// Type `ty` with each of `shadowed`, the types of Kotlin's that a
/// declaration's own names hide, in full.
fn qualified(ty: &str, shadowed: &[String]) -> String {
    let mut out = String::new();
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        match BUILTINS.iter().find(|(name, _)| name == word && shadowed.iter().any(|hidden| hidden == name)) {
            Some((_, full)) => out.push_str(full),
            None => out.push_str(word),
        }
        word.clear();
    };
    for char in ty.chars() {
        if char.is_ascii_alphanumeric() || char == '.' {
            word.push(char);
        } else {
            flush(&mut word, &mut out);
            out.push(char);
        }
    }
    flush(&mut word, &mut out);
    out
}

/// The `@property` docs of `fields`.
fn property_docs(fields: &[Field]) -> Vec<(String, &Doc)> {
    fields.iter().map(|field| (field.name.clone(), &field.doc)).collect()
}

/// An options type of `def`'s fields, so that a registration's fields take
/// the defaults that options do.
fn options_like(def: &TypeDef) -> TypeDef {
    let fields = match &def.kind {
        TypeKind::Registration { fields, .. } | TypeKind::Options { fields, .. } | TypeKind::Record { fields, .. } => {
            fields.clone()
        }
        _ => Vec::new(),
    };
    TypeDef { kind: TypeKind::Options { sized: false, fields }, ..def.clone() }
}

/// A file of the common source set: the header, the package, the imports
/// that `body` uses and `body`.
pub(super) fn file(body: &str) -> String {
    let mut imports = Vec::new();
    for (name, import) in [
        ("Flow<", "kotlinx.coroutines.flow.Flow"),
        ("JsonElement", "kotlinx.serialization.json.JsonElement"),
        ("JsonNull", "kotlinx.serialization.json.JsonNull"),
        ("@JvmInline", "kotlin.jvm.JvmInline"),
    ] {
        if body.contains(name) {
            imports.push(import);
        }
    }
    imports.sort_unstable();
    let mut out = format!("{HEADER}\npackage {PACKAGE}\n");
    if !imports.is_empty() {
        out.push('\n');
        for import in imports {
            let _ = writeln!(out, "import {import}");
        }
    }
    out.push_str(body);
    out
}

/// `Errors.kt`: `ErrorKind`, `MapLibreException` and the exception of each
/// kind, each its category's Kotlin exception too, and the conversions
/// between them and C's statuses.
fn errors() -> String {
    let mut out = String::from(
        "\n/**\n * What kind of error a call failed with, which each exception of the binding names: one for\n * each failing status of the C API, and [STREAM_OVERFLOW].\n */\npublic enum class ErrorKind {\n",
    );
    let failing = || c::Status::ALL.into_iter().filter(|status| *status != c::Status::Ok);
    for status in failing() {
        let _ = writeln!(out, "    /** {} */\n    {},\n", status.summary(), kind_entry(status.name()));
    }
    out.push_str(
        "    /**\n     * A stream that can't drop items held as many as it can, because its collector fell behind,\n     * which ended the stream. Its [StreamOverflowException] is a [FailedException].\n     */\n    STREAM_OVERFLOW,\n}\n",
    );
    out.push_str(
        "\n/** An exception of the library's: the exception of each [ErrorKind]. */\npublic sealed interface MapLibreException {\n    /** The kind of error. */\n    public val kind: ErrorKind\n}\n",
    );
    for status in failing() {
        let name = status.name();
        let base = match status {
            c::Status::Error(kind) => error_bases(kind.category()).kotlin.unwrap_or("RuntimeException"),
            _ => "IllegalStateException",
        };
        let failed = status == c::Status::Error(ErrorKind::Failed);
        let (open, modifier) = if failed { ("open ", "open ") } else { ("", "") };
        let _ = write!(
            out,
            "\n/** {} */\npublic {open}class {name}Exception internal constructor(\n    message: String,\n) : {base}(message), MapLibreException {{\n    override {modifier}val kind: ErrorKind get() = ErrorKind.{}\n}}\n",
            status.summary(),
            kind_entry(name)
        );
    }
    out.push_str(
        "\n/**\n * The error of a stream that held as many items as it can when another came.\n *\n * @property capacity How many items the stream holds.\n */\npublic class StreamOverflowException internal constructor(\n    public val capacity: Int,\n) : FailedException(\"The stream held $capacity items, its capacity, as its collector fell behind.\") {\n    override val kind: ErrorKind get() = ErrorKind.STREAM_OVERFLOW\n}\n",
    );
    out.push_str(
        "\n/** The exception of failing status `status`, with the library's message, or else the status's. */\ninternal fun errorOf(\n    status: Int,\n    message: String,\n): Throwable =\n    when (status) {\n",
    );
    for status in failing() {
        let _ = writeln!(
            out,
            "        {} -> {}Exception(message.ifEmpty {{ \"{}\" }})",
            status.value(),
            status.name(),
            status.summary().replace('"', "\\\"")
        );
    }
    out.push_str(
        "        else -> FailedException(message.ifEmpty { \"The library failed with status $status.\" })\n    }\n",
    );
    out.push_str("\n/** The kind of status `status`, or `null` for success. */\ninternal fun kindOf(status: Int): ErrorKind? =\n    when (status) {\n        0 -> null\n");
    for status in failing() {
        let _ = writeln!(out, "        {} -> ErrorKind.{}", status.value(), kind_entry(status.name()));
    }
    out.push_str("        else -> ErrorKind.FAILED\n    }\n");
    out.push_str("\n/** The status of `kind`, success for `null`. A stream's overflow is a failure. */\ninternal fun statusOf(kind: ErrorKind?): Int =\n    when (kind) {\n        null -> 0\n");
    for status in failing() {
        let _ = writeln!(out, "        ErrorKind.{} -> {}", kind_entry(status.name()), status.value());
    }
    let _ =
        write!(out, "        ErrorKind.STREAM_OVERFLOW -> {}\n    }}\n", c::Status::Error(ErrorKind::Failed).value());
    file(&out)
}
