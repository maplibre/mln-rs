//! The JNI backend's Kotlin (`jniMain`), which the Android target and the
//! desktop JVM target `:jni-host` both compile: `NativeApi`'s `actual`,
//! which calls the binding's JNI library, `libmln_kotlin` (its Rust in
//! [`super::jni`]), through `Jni`'s `external` functions, and the codecs of
//! the values that cross as bytes.
//!
//! Every external takes the call's values as one byte array, which an
//! `Encoder` writes, and an array of the Kotlin objects that the library
//! calls back, and returns its result's bytes, which a `Decoder` reads: the
//! handwritten JNI runtime (bindings/kotlin/src/jniMain) holds both, with the
//! format that [`super::jni`]'s Rust reads and writes alike.

use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::schema::{Function, IdWidth, Pass, Prim, Role, TypeDef, TypeKind, TypeRef};

use super::common::Shape;
use super::{Emitter, HEADER, PACKAGE, PACKAGE_DIR, names, wrap};
use crate::Output;

/// The JNI backend's source directory, which the emitter writes under.
pub(super) const JNI_DIR: &str = "jniMain";

/// The Kotlin object of the externals, whose JNI names the Rust exports
/// take.
pub(super) const JNI_CLASS: &str = "Jni";

impl Emitter<'_, '_> {
    /// The JNI backend's files: `NativeApi`'s `actual`, the externals and
    /// the codecs.
    pub(super) fn android_files(&self) -> Result<Vec<Output>, String> {
        let dir = PathBuf::from(JNI_DIR).join(PACKAGE_DIR);
        let mut api = String::from(
            "\n/** The library's functions, through the binding's JNI library. */\ninternal actual object NativeApi {\n",
        );
        let mut externals = format!(
            "\n/**\n * The binding's JNI library, whose exports each take a call's values as bytes and the objects\n * that the library calls back, and return the call's result as bytes.\n */\ninternal object {JNI_CLASS} {{\n    init {{\n        JniRuntime.load()\n    }}\n"
        );
        for function in self.jni_functions() {
            api.push('\n');
            api.push_str(&self.android_function(function)?);
            let _ = write!(
                externals,
                "\n    @JvmStatic\n    external fun {}(\n        args: ByteArray,\n        refs: Array<Any?>?,\n    ): ByteArray?\n",
                Self::native_name(function)
            );
        }
        for def in self.single_phase_releases() {
            let release = def.c.release.as_deref().unwrap_or_default();
            let receiver = names::camel(super::c_abi::receiver(def)?);
            let _ = write!(
                api,
                "\n    actual fun {}({receiver}: {}) {{\n        {receiver}.handle.close()\n    }}\n",
                Self::release_name(release),
                names::ty(&def.id)
            );
        }
        api.push_str("}\n");
        externals.push_str("}\n");
        let mut codecs = String::new();
        for def in &self.api().types {
            if self.skipped_types.contains_key(&def.id) {
                continue;
            }
            codecs.push_str(&self.android_codecs(def)?);
        }
        Ok(vec![
            Output { path: dir.join("NativeApi.jni.kt"), contents: android_file(&api) },
            Output { path: dir.join("Jni.kt"), contents: android_file(&externals) },
            Output { path: dir.join("Codecs.jni.kt"), contents: android_file(&codecs) },
        ])
    }

    /// The functions that `NativeApi` declares, in order.
    pub(super) fn jni_functions(&self) -> impl Iterator<Item = &Function> {
        self.api().functions.iter().filter(|function| !self.skipped_functions.contains_key(&function.id))
    }

    /// `NativeApi`'s `actual` of `function`.
    fn android_function(&self, function: &Function) -> Result<String, String> {
        let shape = self.shape(function)?;
        let (params, returns) = self.native_signature(function)?;
        let name = Self::native_name(function);
        let receiver = self.receiver(function)?;
        let mut writes = Vec::new();
        if let Some((receiver_name, _)) = &receiver {
            writes.push(format!("writeHandle({receiver_name}.handle)"));
        }
        for param in &function.params {
            if let Shape::Stream { param: stream, registration, callback } = shape
                && stream == param.name
            {
                if let TypeKind::Registration { fields, .. } = &self.model.ty(registration)?.kind {
                    for field in fields {
                        writes.push(self.kotlin_write(&field.ty, &names::camel(&field.name), 0)?);
                    }
                }
                writes.push(format!("writeRef(JniSink(sink) {{ {} }})", self.stream_item(callback)?));
                continue;
            }
            writes.push(self.kotlin_write(&param.ty, &names::camel(&param.name), 0)?);
        }
        match shape {
            Shape::Completion(value) => {
                let read = match value {
                    Some(value) => self.kotlin_read(value, true)?,
                    None => String::new(),
                };
                writes.push(format!("writeRef(JniCompletion(completion) {{ {read} }})"));
            }
            Shape::Started(_) => writes.push("writeRef(JniCompletion(completion) { })".to_owned()),
            Shape::Stream { .. } if matches!(function.result, Some(TypeRef::Completion(_))) => {
                writes.push("writeRef(JniCompletion(completion) { })".to_owned());
            }
            _ => {}
        }
        let head = wrap(&format!("    actual fun {name}("), &params, &format!("){returns}"), 4);
        let body: Vec<String> = writes.iter().map(|write| write.replace('\n', "\n    ")).collect();
        let call = if body.is_empty() {
            format!("call({JNI_CLASS}::{name}) {{}}")
        } else {
            format!("call({JNI_CLASS}::{name}) {{\n            {}\n        }}", body.join("\n            "))
        };
        let result = match shape {
            Shape::Started(_) => Some("readHandle()".to_owned()),
            Shape::Value if function.role == Role::Constructor => Some("readHandle()".to_owned()),
            Shape::Value if function.role != Role::Dispose => match &function.result {
                Some(result) => Some(self.kotlin_read(result, true)?),
                None => None,
            },
            _ => None,
        };
        if function.role == Role::Dispose {
            let (receiver_name, _) = receiver.ok_or_else(|| format!("`{}` has no receiver", function.id))?;
            return Ok(format!(
                "{head} {{\n        if (!{receiver_name}.handle.owned) return\n        {}\n        {receiver_name}.handle.retire()\n    }}\n",
                call.replace('\n', "\n    ")
            ));
        }
        // The handles that the call takes from the binding.
        let mut after = Vec::new();
        if function.role == Role::Release || function.consumes || function.retires {
            let (receiver_name, _) = receiver.as_ref().ok_or_else(|| format!("`{}` has no receiver", function.id))?;
            after.push(format!("{receiver_name}.handle.retire()"));
        }
        for param in function.params.iter().filter(|param| param.pass == Pass::Consumed) {
            let question = if matches!(param.ty, TypeRef::Optional(_)) { "?" } else { "" };
            after.push(format!("{}{question}.handle{question}.retire()", names::camel(&param.name)));
        }
        Ok(match result {
            Some(read) if after.is_empty() && is_call(&read) => format!("{head} =\n        {call}.{read}\n"),
            Some(read) if after.is_empty() => format!("{head} =\n        {call}.run {{ {read} }}\n"),
            Some(read) => format!(
                "{head} {{\n        val result = {}.run {{ {read} }}\n        {}\n        return result\n    }}\n",
                call.replace('\n', "\n    "),
                after.join("\n        ")
            ),
            None => format!(
                "{head} {{\n        {}\n{}    }}\n",
                call.replace('\n', "\n    "),
                after.iter().fold(String::new(), |mut out, line| {
                    let _ = writeln!(out, "        {line}");
                    out
                })
            ),
        })
    }

    /// The item of the stream of callback `callback` that a `Decoder` reads:
    /// a batch's item, or the record of a call's arguments.
    fn stream_item(&self, callback: &str) -> Result<String, String> {
        let TypeKind::Callback { params, stream: Some(stream), .. } = &self.model.ty(callback)?.kind else {
            return Err(format!("`{callback}` has no stream"));
        };
        if stream.batch {
            return self.kotlin_read(&TypeRef::Ref(stream.item.clone()), false);
        }
        let mut args = Vec::new();
        for param in params {
            let value = self.kotlin_read(&param.ty, param.pass == Pass::Owned)?;
            args.push(format!("{} = {value}", names::camel(&param.name)));
        }
        Ok(wrap(&format!("{}(", names::ty(&stream.item)), &args, ")", 12))
    }

    /// The statement that writes `value`, of `ty`, with an `Encoder` as its
    /// receiver, at lambda depth `depth`.
    fn kotlin_write(&self, ty: &TypeRef, value: &str, depth: usize) -> Result<String, String> {
        let item = if depth == 0 { "item".to_owned() } else { format!("item{depth}") };
        Ok(match ty {
            TypeRef::Prim(prim_ty) => format!("write{}({value})", prim_name(*prim_ty)),
            TypeRef::String => format!("writeString({value})"),
            TypeRef::Json => format!("writeJson({value})"),
            TypeRef::Optional(inner) if **inner == TypeRef::Json => {
                format!("writeOptional({value}.takeIf {{ it != JsonNull }}) {{ writeJson(it) }}")
            }
            TypeRef::Bytes => format!("writeBytes({value})"),
            TypeRef::List(inner) => {
                format!("writeList({value}) {{ {item} -> {} }}", self.kotlin_write(inner, &item, depth + 1)?)
            }
            TypeRef::Optional(inner) => {
                format!("writeOptional({value}) {{ {item} -> {} }}", self.kotlin_write(inner, &item, depth + 1)?)
            }
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Enum { .. } => format!("writeUInt({value}.value)"),
                    TypeKind::Flags { repr, .. } => {
                        format!("write{}({value}.bits)", if repr.bits() == 64 { "ULong" } else { "UInt" })
                    }
                    TypeKind::Newtype { inner } => self.kotlin_write(inner, &format!("{value}.value"), depth)?,
                    TypeKind::Object { .. } => format!("writeHandle({value}.handle)"),
                    TypeKind::Registration { callback, .. } => {
                        self.kotlin_write(&TypeRef::Ref(callback.clone()), value, depth)?
                    }
                    TypeKind::Callback { synchronous: true, .. } => {
                        format!("writeRef({}({value}))", callback_name(id))
                    }
                    TypeKind::Callback { .. } => return Err(format!("`{id}` streams its calls")),
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } if fields.is_empty() => {
                        "Unit".to_owned()
                    }
                    _ => format!("write{}({value})", names::ty(id)),
                }
            }
            TypeRef::NativePointer => format!("writeLong({value})"),
            TypeRef::NativeId(IdWidth::U32) => format!("writeUInt({value})"),
            TypeRef::WebObject => format!("writeUInt(webObjectId({value}))"),
            TypeRef::NativeId(IdWidth::U64) => format!("writeULong({value})"),
            TypeRef::ErrorKind => format!("writeInt(statusOf({value}))"),
            TypeRef::Wake => format!("writeWake({value})"),
            TypeRef::Completion(_) | TypeRef::Started(_) => return Err(format!("{ty:?} is no value")),
        })
    }

    /// The expression that reads a value of `ty` with a `Decoder` as its
    /// receiver; an object that it reads is the caller's own when `owned`.
    fn kotlin_read(&self, ty: &TypeRef, owned: bool) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(prim_ty) => format!("read{}()", prim_name(*prim_ty)),
            TypeRef::String => "readString()".to_owned(),
            TypeRef::Json => "readJson()".to_owned(),
            TypeRef::Optional(inner) if **inner == TypeRef::Json => {
                "readOptional { readJson() } ?: JsonNull".to_owned()
            }
            TypeRef::Bytes => "readBytes()".to_owned(),
            TypeRef::List(inner) => format!("readList {{ {} }}", self.kotlin_read(inner, owned)?),
            TypeRef::Optional(inner) => format!("readOptional {{ {} }}", self.kotlin_read(inner, owned)?),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let name = names::ty(id);
                match &def.kind {
                    TypeKind::Flags { repr, .. } => {
                        format!("{name}(read{}())", if repr.bits() == 64 { "ULong" } else { "UInt" })
                    }
                    TypeKind::Newtype { inner } => format!("{name}({})", self.kotlin_read(inner, owned)?),
                    TypeKind::Object { .. } => format!("readObject(owned = {owned}) {{ {name}(it) }}"),
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } if fields.is_empty() => name,
                    TypeKind::Callback { .. } | TypeKind::Registration { .. } => {
                        return Err(format!("the library gives no `{id}`"));
                    }
                    _ => format!("read{name}()"),
                }
            }
            TypeRef::NativePointer => "readLong()".to_owned(),
            TypeRef::NativeId(IdWidth::U32) => "readUInt()".to_owned(),
            TypeRef::WebObject => "webObjectOf(readUInt())".to_owned(),
            TypeRef::NativeId(IdWidth::U64) => "readULong()".to_owned(),
            TypeRef::ErrorKind => "readErrorKind()".to_owned(),
            TypeRef::Wake | TypeRef::Completion(_) | TypeRef::Started(_) => {
                return Err(format!("the library gives no {ty:?}"));
            }
        })
    }

    /// The codecs of `def` that the JNI backend needs: an enum's both ways,
    /// a record's, options' or union's each way that a call takes it, and a
    /// synchronous callback's `JniCallback`.
    fn android_codecs(&self, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut out = String::new();
        let into = self.encoded.contains(&def.id);
        let out_of = self.decoded.contains(&def.id);
        match &def.kind {
            TypeKind::Enum { .. } => {
                let _ = write!(
                    out,
                    "\ninternal fun Decoder.read{name}(): {name} {{\n    val raw = readUInt()\n    return {name}.entries.firstOrNull {{ it.value == raw }} ?: throw unknownValue(\"{name}\", raw.toLong())\n}}\n"
                );
            }
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } if !fields.is_empty() => {
                if into {
                    let mut writes = Vec::new();
                    for field in fields {
                        writes.push(self.kotlin_write(
                            &field.ty,
                            &format!("value.{}", names::camel(&field.name)),
                            0,
                        )?);
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun Encoder.write{name}(value: {name}) {{\n    {}\n}}\n",
                        writes.join("\n    ")
                    );
                }
                if out_of {
                    let mut args = Vec::new();
                    for field in fields {
                        args.push(format!("{} = {}", names::camel(&field.name), self.kotlin_read(&field.ty, false)?));
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun Decoder.read{name}(): {name} =\n    {}\n",
                        wrap(&format!("{name}("), &args, ")", 4)
                    );
                }
            }
            TypeKind::Union { variants, .. } => {
                if into {
                    let mut arms = Vec::new();
                    for (index, variant) in variants.iter().enumerate() {
                        let variant_name = names::pascal(&variant.name);
                        match &variant.payload {
                            Some(payload) => arms.push(format!(
                                "is {name}.{variant_name} -> {{\n            writeUInt({index}u)\n            {}\n        }}",
                                self.kotlin_write(payload, "value.value", 0)?
                            )),
                            None => arms.push(format!("{name}.{variant_name} -> writeUInt({index}u)")),
                        }
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun Encoder.write{name}(value: {name}) {{\n    when (value) {{\n        {}\n    }}\n}}\n",
                        arms.join("\n\n        ")
                    );
                }
                if out_of {
                    let mut arms = Vec::new();
                    for (index, variant) in variants.iter().enumerate() {
                        let variant_name = names::pascal(&variant.name);
                        match &variant.payload {
                            Some(payload) => arms.push(format!(
                                "{index}u -> {name}.{variant_name}({})",
                                self.kotlin_read(payload, false)?
                            )),
                            None => arms.push(format!("{index}u -> {name}.{variant_name}")),
                        }
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun Decoder.read{name}(): {name} =\n    when (val variant = readUInt()) {{\n        {}\n        else -> throw unknownValue(\"{name}\", variant.toLong())\n    }}\n",
                        arms.join("\n        ")
                    );
                }
            }
            TypeKind::Callback { synchronous: true, method, params, returns, .. } if self.android_callback(&def.id) => {
                let mut args = Vec::new();
                for param in params {
                    args.push(self.kotlin_read(&param.ty, param.pass == Pass::Owned)?);
                }
                let invoke = wrap(&format!("target.{}(", names::camel(method)), &args, ")", 8);
                let body = match returns {
                    Some(returns) => {
                        let write = self.kotlin_write(returns, "result", 0)?;
                        format!("{{ out ->\n        val result = {invoke}\n        out.{write}\n    }}")
                    }
                    None => format!("{{ {invoke} }}"),
                };
                let _ = write!(
                    out,
                    "\n/** The `JniCallback` of [target], which reads its arguments and writes its result. */\ninternal fun {}(target: {name}): JniCallback =\n    JniCallback {body}\n",
                    callback_name(&def.id)
                );
            }
            _ => {}
        }
        Ok(out)
    }

    /// Whether a call hands the library synchronous callback `id`.
    pub(super) fn android_callback(&self, id: &str) -> bool {
        self.jni_functions().any(|function| self.callbacks(function).iter().any(|callback| callback == id))
            || self.jni_functions().any(|function| function.params.iter().any(|param| super::ty_names(&param.ty, id)))
    }
}

/// The name of the function that wraps synchronous callback `id` as a
/// `JniCallback`.
fn callback_name(id: &str) -> String {
    format!("jni{}", names::ty(id))
}

/// Whether `expression` is one call of a `Decoder`'s, which a call's result
/// takes by a dot.
fn is_call(expression: &str) -> bool {
    expression.starts_with("read") && expression.ends_with("()") && !expression.contains(' ')
}

/// The name that a `Decoder`'s and an `Encoder`'s functions give `prim`.
fn prim_name(prim: Prim) -> &'static str {
    super::prim(prim)
}

/// A file of the JNI source set: the header, the package, the imports that
/// `body` uses and `body`.
fn android_file(body: &str) -> String {
    let mut imports = Vec::new();
    for (name, import) in
        [("JsonElement", "kotlinx.serialization.json.JsonElement"), ("JsonNull", "kotlinx.serialization.json.JsonNull")]
    {
        if body.contains(name) {
            imports.push(import);
        }
    }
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
