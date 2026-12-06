//! The browser backend's Kotlin (`webMain`), which Kotlin/JS and Kotlin/Wasm
//! share: `NativeApi`'s `actual`, which calls the TypeScript binding's
//! native module, the table of functions that its browser package loads
//! (bindings/typescript), the module's external declaration, and the codecs
//! of the JavaScript values that cross.
//!
//! The module takes and gives the TypeScript binding's own values, as its
//! plan ([`crate::emit::typescript::plan`]) shapes them: a record is a plain
//! object of its fields, an enum a kebab-case string, a union an object
//! with a `kind`, an object the one JavaScript object of the library's
//! object, a completion a promise and a stream callback's calls a stream,
//! an async iterator. The handwritten web runtime
//! (bindings/kotlin/src/webMain) holds the values' conversions, the handles
//! and the bridges from promises, streams and wakes to the common runtime's
//! completions, sinks and wakes. A callback that the library waits for has
//! no form in a browser, whose one thread can't run it while the library
//! waits: a call that would take one throws `UnsupportedException`.

use std::fmt::Write as _;
use std::path::PathBuf;

use mln_ffi_model::c::Status;
use mln_ffi_model::naming::snake;
use mln_ffi_model::schema::{Function, IdWidth, Pass, Prim, Role, TypeDef, TypeKind, TypeRef};

use super::common::{Shape, kind_entry};
use super::{Emitter, HEADER, PACKAGE, PACKAGE_DIR, names, wrap};
use crate::Output;
use crate::emit::adapter::{self, Delivery, ParamPlan, supplied};
use crate::emit::typescript::names as ts_names;
use crate::emit::typescript::plan::{ArgType, Plan as TsPlan, TsFunction, VariantShape};

/// The browser backend's source directory, which the emitter writes under.
const WEB_DIR: &str = "webMain";

/// The message of a call that would hand the library a callback that it
/// waits for.
const WAITED: &str =
    "throw UnsupportedException(\"A browser has no thread that could run a callback while the library waits for it.\")";

impl Emitter<'_, '_> {
    /// The browser backend's files: the native module's declaration,
    /// `NativeApi`'s `actual` and the codecs.
    pub(super) fn web_files(&self) -> Result<Vec<Output>, String> {
        let ts = TsPlan::new(self.model)?;
        let dir = PathBuf::from(WEB_DIR).join(PACKAGE_DIR);
        let mut module = String::from(
            "\n/**\n * The TypeScript binding's native module in a browser: a function for each of the binding\n * surface's, which takes and gives the package's JavaScript values.\n */\ninternal external interface NativeModule : RuntimeModule {\n",
        );
        let mut api = String::from(
            "\n/** The library's functions, through the TypeScript binding's native module. */\ninternal actual object NativeApi {\n",
        );
        let mut first = true;
        for function in self.jni_functions() {
            api.push('\n');
            let ts_function = ts.function_of(function);
            api.push_str(&self.web_function(function, ts_function)?);
            if let Some(ts_function) = ts_function {
                if !first {
                    module.push('\n');
                }
                first = false;
                module.push_str(&self.web_external(ts_function)?);
            }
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
        module.push_str("}\n");
        let mut codecs = error_kind_codecs();
        for def in &self.api().types {
            if self.skipped_types.contains_key(&def.id) {
                continue;
            }
            codecs.push_str(&self.web_codecs(&ts, def)?);
        }
        Ok(vec![
            Output { path: dir.join("NativeModule.web.kt"), contents: web_file(&module) },
            Output { path: dir.join("NativeApi.web.kt"), contents: web_file(&api) },
            Output { path: dir.join("Codecs.web.kt"), contents: web_file(&codecs) },
        ])
    }

    /// The external declaration of `function`'s function of the native
    /// module, under the name of `NativeApi`'s.
    fn web_external(&self, function: &TsFunction<'_>) -> Result<String, String> {
        let mut params = Vec::new();
        if let Some(receiver) = self.web_receiver(function)? {
            params.push(format!("{receiver}: JsAny"));
        }
        for arg in &function.args {
            params.push(format!("{}: JsAny?", external_param(&arg.name)));
        }
        let returns = match (function.shape, &function.returns) {
            (adapter::Shape::Class, _) | (_, adapter::Returns::Nothing) => String::new(),
            (_, adapter::Returns::Completion(_) | adapter::Returns::Started(_)) => ": Promise<JsAny?>".to_owned(),
            (_, adapter::Returns::Stream { .. }) => ": JsAny".to_owned(),
            (_, adapter::Returns::Value(_)) => ": JsAny?".to_owned(),
        };
        let head = wrap(&format!("    fun {}(", Self::native_name(function.model)), &params, &format!("){returns}"), 4);
        Ok(format!("    @JsName(\"{}\")\n{head}\n", function.native))
    }

    /// The name of the native module's receiver of `function`, the object
    /// that a method, or the class's constructor, which makes it its
    /// object, takes first.
    fn web_receiver(&self, function: &TsFunction<'_>) -> Result<Option<String>, String> {
        match (&function.model.owner, function.shape) {
            (Some(owner), adapter::Shape::Method) => {
                Ok(Some(names::camel(super::c_abi::receiver(self.model.ty(owner)?)?)))
            }
            (Some(_), adapter::Shape::Class) => Ok(Some("created".to_owned())),
            _ => Ok(None),
        }
    }

    /// `NativeApi`'s `actual` of `function`, which calls `ts`, its function
    /// of the native module, if it has one.
    fn web_function(&self, function: &Function, ts: Option<&TsFunction<'_>>) -> Result<String, String> {
        let shape = self.shape(function)?;
        let (params, returns) = self.native_signature(function)?;
        let name = Self::native_name(function);
        let head = wrap(&format!("    actual fun {name}("), &params, &format!("){returns}"), 4);
        let refused = |reason: &str| -> String {
            if returns.is_empty() {
                format!("{head} {{\n        {reason}\n    }}\n")
            } else {
                format!("{head} =\n        {reason}\n")
            }
        };
        let Some(ts) = ts else {
            return Ok(refused(&format!(
                "throw UnsupportedException(\"The browser's library has no `{}`.\")",
                function.id
            )));
        };
        let Some(args) = self.web_args(function, ts)? else { return Ok(refused(WAITED)) };
        let receiver = self.receiver(function)?;
        let mut call_args = Vec::new();
        if let Some((receiver_name, _)) = &receiver {
            call_args.push(format!("{receiver_name}.handle.js"));
        } else if ts.shape == adapter::Shape::Class {
            call_args.push("created".to_owned());
        }
        call_args.extend(args);
        if function.role == Role::Dispose {
            let (receiver_name, _) = receiver.ok_or_else(|| format!("`{}` has no receiver", function.id))?;
            return Ok(format!("{head} {{\n        {receiver_name}.handle.dispose {{ library.{name}(it) }}\n    }}\n"));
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
        let call = Call { name: &name, args: &call_args };
        // The statements that make the call, and the value that it returns, as the text around the
        // call, which the statements that take the handles follow.
        let mut lines: Vec<String> = Vec::new();
        let mut result: Option<(String, String)> = None;
        match shape {
            Shape::Value if function.role == Role::Constructor => {
                if ts.shape == adapter::Shape::Class {
                    lines.push("val created = jsObject()".to_owned());
                    lines.push(call.place("", ""));
                    lines.push("return ObjectHandle.own(created)".to_owned());
                } else {
                    result = Some(("ObjectHandle.own(".to_owned(), ".given())".to_owned()));
                }
            }
            Shape::Value => match &function.result {
                Some(value) => result = Some(around(&self.web_decode(value, MARK, true, 0)?)),
                None => lines.push(call.place("", "")),
            },
            Shape::Completion(value) => {
                let decode = match value {
                    Some(value) => format!(" {} ", self.web_decode(value, "it", true, 0)?),
                    None => " ".to_owned(),
                };
                lines.push(call.place("", &format!(".settle(completion) {{{decode}}}")));
            }
            Shape::Started(_) => result = Some(("ObjectHandle.started(".to_owned(), ", completion)".to_owned())),
            Shape::Stream { callback, .. } => {
                let stream = self.stream(callback)?;
                let completion = if matches!(function.result, Some(TypeRef::Completion(_))) {
                    "completion"
                } else {
                    "sink.completion"
                };
                let suffix = format!(
                    ".drainInto(sink, {}, {completion}) {{ {} }}",
                    stream.capacity,
                    self.web_stream_item(callback)?
                );
                lines.push(call.place("", &suffix));
            }
        }
        match result {
            Some((prefix, suffix)) if lines.is_empty() && after.is_empty() => {
                return Ok(format!("{head} =\n        {}\n", call.place(&prefix, &suffix)));
            }
            Some((prefix, suffix)) if after.is_empty() => {
                lines.push(call.place(&format!("return {prefix}"), &suffix));
            }
            Some((prefix, suffix)) => {
                lines.push(call.place(&format!("val result = {prefix}"), &suffix));
                lines.extend(after);
                lines.push("return result".to_owned());
            }
            None => lines.extend(after),
        }
        Ok(format!("{head} {{\n        {}\n    }}\n", lines.join("\n        ")))
    }

    /// The Kotlin of each of `ts`'s arguments, in its order, from
    /// `function`'s parameters in `NativeApi`, or `None` where `function`
    /// takes a callback that the library waits for.
    fn web_args(&self, function: &Function, ts: &TsFunction<'_>) -> Result<Option<Vec<String>>, String> {
        let mut args: Vec<Option<String>> = vec![None; ts.args.len()];
        for (param, plan) in function.params.iter().zip(&ts.params) {
            let name = names::camel(&param.name);
            match plan {
                ParamPlan::Value { arg } => args[*arg] = Some(self.web_encode(&param.ty, &name, 0)?),
                ParamPlan::Options { def, fields, .. } => {
                    let slot = fields.first().map(|(_, slot)| *slot).or_else(|| {
                        ts.args
                            .iter()
                            .position(|arg| matches!(arg.ty, ArgType::Options(options) if options.id == def.id))
                    });
                    if let Some(slot) = slot {
                        args[slot] = Some(self.web_encode(&param.ty, &name, 0)?);
                    }
                }
                ParamPlan::Registration { delivery: Delivery::Rules { .. }, .. } => return Ok(None),
                ParamPlan::Registration { fields, .. } => {
                    let Some((_, slot)) = fields.first() else { continue };
                    let mut entries = Vec::new();
                    for (field, _) in fields {
                        let field_name = names::camel(&field.name);
                        entries.push(format!(
                            "\"{}\" to {}",
                            ts_names::camel(&field.name),
                            self.web_encode(&field.ty, &field_name, 0)?
                        ));
                    }
                    args[*slot] = Some(wrap("jsObject(", &entries, ")", 12));
                }
            }
        }
        // An argument that the call leaves out is none.
        Ok(Some(args.into_iter().map(|arg| arg.unwrap_or_else(|| "null".to_owned())).collect()))
    }

    /// The item of the stream of callback `callback` that the lambda's `it`
    /// holds: a batch's item, or the record of a call's arguments.
    fn web_stream_item(&self, callback: &str) -> Result<String, String> {
        let TypeKind::Callback { params, stream: Some(stream), .. } = &self.model.ty(callback)?.kind else {
            return Err(format!("`{callback}` has no stream"));
        };
        if stream.batch {
            return self.web_decode(&TypeRef::Ref(stream.item.clone()), "it", false, 0);
        }
        let mut args = Vec::new();
        for param in params {
            let value = format!("it[\"{}\"]", ts_names::camel(&param.name));
            let value = self.web_decode(&param.ty, &value, param.pass == Pass::Owned, 1)?;
            args.push(format!("{} = {value}", names::camel(&param.name)));
        }
        Ok(wrap(&format!("{}(", names::ty(&stream.item)), &args, ")", 12))
    }

    /// The JavaScript value of `value`, of `ty`, at lambda depth `depth`.
    fn web_encode(&self, ty: &TypeRef, value: &str, depth: usize) -> Result<String, String> {
        let item = if depth == 0 { "item".to_owned() } else { format!("item{depth}") };
        Ok(match ty {
            TypeRef::Prim(prim_ty) => encode_prim(*prim_ty, value),
            TypeRef::String => format!("jsString({value})"),
            TypeRef::Json => format!("jsJson({value})"),
            TypeRef::Optional(inner) if **inner == TypeRef::Json => format!("jsJson({value})"),
            TypeRef::Bytes => format!("jsBytes({value})"),
            TypeRef::List(inner) => match lambda(&self.web_encode(inner, MARK, depth + 1)?, &item) {
                Lambda::Reference(function) => format!("jsArray({value}, {function})"),
                Lambda::Block(block) => format!("jsArray({value}) {block}"),
                Lambda::Member(member) => format!("jsArray({value}) {{ it{member} }}"),
                Lambda::Identity => format!("jsArray({value}) {{ it }}"),
            },
            TypeRef::Optional(inner) => match lambda(&self.web_encode(inner, MARK, depth + 1)?, &item) {
                Lambda::Reference(function) => format!("{value}?.let({function})"),
                Lambda::Block(block) => format!("{value}?.let {block}"),
                Lambda::Member(member) => format!("{value}?{member}"),
                Lambda::Identity => value.to_owned(),
            },
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Flags { repr, .. } if repr.bits() == 64 => format!("jsBigInt({value}.bits)"),
                    TypeKind::Flags { .. } => format!("jsNumber({value}.bits.toDouble())"),
                    TypeKind::Newtype { inner } => self.web_encode(inner, &format!("{value}.value"), depth)?,
                    TypeKind::Object { .. } => format!("{value}.handle.js"),
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } if fields.is_empty() => {
                        "jsObject()".to_owned()
                    }
                    TypeKind::Callback { .. } | TypeKind::Registration { .. } => {
                        return Err(format!("a browser takes no `{id}`, which the library would wait for"));
                    }
                    _ => format!("encode{}({value})", names::ty(id)),
                }
            }
            TypeRef::NativePointer | TypeRef::NativeId(IdWidth::U64) => format!("jsBigInt({value})"),
            TypeRef::NativeId(IdWidth::U32) => format!("jsNumber({value}.toDouble())"),
            TypeRef::WebObject => value.to_owned(),
            TypeRef::ErrorKind => format!("encodeErrorKind({value})"),
            TypeRef::Wake => format!("jsWake({value})"),
            TypeRef::Completion(_) | TypeRef::Started(_) => return Err(format!("{ty:?} is no value")),
        })
    }

    /// The Kotlin value of JavaScript value `value`, of `ty`, at lambda
    /// depth `depth`; an object that it holds is the caller's own when
    /// `owned`.
    fn web_decode(&self, ty: &TypeRef, value: &str, owned: bool, depth: usize) -> Result<String, String> {
        let item = if depth == 0 { "item".to_owned() } else { format!("item{depth}") };
        Ok(match ty {
            TypeRef::Prim(prim_ty) => format!("{value}.as{}()", decode_prim(*prim_ty)),
            TypeRef::String => format!("{value}.asString()"),
            TypeRef::Json => format!("{value}.asJson()"),
            TypeRef::Optional(inner) if **inner == TypeRef::Json => format!("{value}.asJson()"),
            TypeRef::Bytes => format!("{value}.asBytes()"),
            TypeRef::List(inner) => match lambda(&self.web_decode(inner, MARK, owned, depth + 1)?, &item) {
                Lambda::Reference(function) => format!("{value}.asList({function})"),
                Lambda::Block(block) => format!("{value}.asList {block}"),
                Lambda::Member(member) => format!("{value}.asList {{ it{member} }}"),
                Lambda::Identity => format!("{value}.asList {{ it }}"),
            },
            TypeRef::Optional(inner) => match lambda(&self.web_decode(inner, MARK, owned, depth + 1)?, &item) {
                Lambda::Reference(function) => format!("{value}?.let({function})"),
                Lambda::Block(block) => format!("{value}?.let {block}"),
                Lambda::Member(member) => format!("{value}?{member}"),
                Lambda::Identity => value.to_owned(),
            },
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                let name = names::ty(id);
                match &def.kind {
                    TypeKind::Flags { repr, .. } if repr.bits() == 64 => format!("{name}({value}.asULong())"),
                    TypeKind::Flags { .. } => format!("{name}({value}.asUInt())"),
                    TypeKind::Newtype { inner } => format!("{name}({})", self.web_decode(inner, value, owned, depth)?),
                    TypeKind::Object { .. } => format!("objectOf({value}, owned = {owned}) {{ {name}(it) }}"),
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } if fields.is_empty() => name,
                    TypeKind::Callback { .. } | TypeKind::Registration { .. } => {
                        return Err(format!("the library gives no `{id}`"));
                    }
                    _ => format!("decode{name}({value})"),
                }
            }
            TypeRef::NativePointer => format!("{value}.asLong()"),
            TypeRef::NativeId(IdWidth::U32) => format!("{value}.asUInt()"),
            TypeRef::NativeId(IdWidth::U64) => format!("{value}.asULong()"),
            TypeRef::WebObject => format!("{value}.given().asWebObject()"),
            TypeRef::ErrorKind => format!("decodeErrorKind({value})"),
            TypeRef::Wake | TypeRef::Completion(_) | TypeRef::Started(_) => {
                return Err(format!("the library gives no {ty:?}"));
            }
        })
    }

    /// The codecs of `def` that the browser backend needs: an enum's both
    /// ways, and a record's, options' or union's each way that a call
    /// takes it.
    fn web_codecs(&self, ts: &TsPlan<'_>, def: &TypeDef) -> Result<String, String> {
        let name = names::ty(&def.id);
        let mut out = String::new();
        let into = self.encoded.contains(&def.id);
        let out_of = self.decoded.contains(&def.id);
        match &def.kind {
            TypeKind::Enum { values, .. } => {
                let encodes: Vec<String> = values
                    .iter()
                    .map(|value| {
                        format!("{name}.{} -> \"{}\"", names::screaming(&value.name), ts_names::kebab(&value.name))
                    })
                    .collect();
                let decodes: Vec<String> = values
                    .iter()
                    .map(|value| {
                        format!("\"{}\" -> {name}.{}", ts_names::kebab(&value.name), names::screaming(&value.name))
                    })
                    .collect();
                let _ = write!(
                    out,
                    "\ninternal fun encode{name}(value: {name}): JsAny =\n    jsString(\n        when (value) {{\n            {}\n        }},\n    )\n\ninternal fun decode{name}(value: JsAny?): {name} =\n    when (val kind = value.asString()) {{\n        {}\n        else -> throw unknownName(\"{name}\", kind)\n    }}\n",
                    encodes.join("\n            "),
                    decodes.join("\n        ")
                );
            }
            TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } if !fields.is_empty() => {
                if into {
                    let mut entries = Vec::new();
                    let mut guards = Vec::new();
                    for field in fields {
                        let member = format!("value.{}", names::camel(&field.name));
                        if supplied(self.model, &field.ty) {
                            guards.push(format!("if ({member} != null) {WAITED}"));
                            continue;
                        }
                        entries.push(format!(
                            "\"{}\" to {}",
                            ts_names::camel(&field.name),
                            self.web_encode(&field.ty, &member, 0)?
                        ));
                    }
                    let object = wrap("jsObject(", &entries, ")", 4);
                    if guards.is_empty() {
                        let _ = write!(out, "\ninternal fun encode{name}(value: {name}): JsAny =\n    {object}\n");
                    } else {
                        let _ = write!(
                            out,
                            "\ninternal fun encode{name}(value: {name}): JsAny {{\n    {}\n    return {object}\n}}\n",
                            guards.join("\n    ")
                        );
                    }
                }
                if out_of {
                    let mut args = Vec::new();
                    for field in fields {
                        let value = format!("value[\"{}\"]", ts_names::camel(&field.name));
                        args.push(format!(
                            "{} = {}",
                            names::camel(&field.name),
                            self.web_decode(&field.ty, &value, false, 0)?
                        ));
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun decode{name}(value: JsAny?): {name} =\n    {}\n",
                        wrap(&format!("{name}("), &args, ")", 4)
                    );
                }
            }
            TypeKind::Union { variants, .. } => {
                if into {
                    let mut arms = Vec::new();
                    for variant in variants {
                        let variant_name = names::pascal(&variant.name);
                        let kind = ts_names::kebab(&variant.name);
                        arms.push(match (ts.variant_shape(variant), &variant.payload) {
                            (VariantShape::Flat(_), Some(payload)) => format!(
                                "is {name}.{variant_name} -> withKind({}, \"{kind}\")",
                                self.web_encode(payload, "value.value", 0)?
                            ),
                            (VariantShape::Value, Some(payload)) => format!(
                                "is {name}.{variant_name} -> jsObject(\"kind\" to jsString(\"{kind}\"), \"value\" to {})",
                                self.web_encode(payload, "value.value", 0)?
                            ),
                            _ => format!("{name}.{variant_name} -> jsObject(\"kind\" to jsString(\"{kind}\"))"),
                        });
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun encode{name}(value: {name}): JsAny =\n    when (value) {{\n        {}\n    }}\n",
                        arms.join("\n        ")
                    );
                }
                if out_of {
                    let mut arms = Vec::new();
                    for variant in variants {
                        let variant_name = names::pascal(&variant.name);
                        let kind = ts_names::kebab(&variant.name);
                        arms.push(match (ts.variant_shape(variant), &variant.payload) {
                            (VariantShape::Flat(_), Some(payload)) => format!(
                                "\"{kind}\" -> {name}.{variant_name}({})",
                                self.web_decode(payload, "value", false, 0)?
                            ),
                            (VariantShape::Value, Some(payload)) => format!(
                                "\"{kind}\" -> {name}.{variant_name}({})",
                                self.web_decode(payload, "value[\"value\"]", false, 0)?
                            ),
                            _ => format!("\"{kind}\" -> {name}.{variant_name}"),
                        });
                    }
                    let _ = write!(
                        out,
                        "\ninternal fun decode{name}(value: JsAny?): {name} =\n    when (val kind = value[\"kind\"].asString()) {{\n        {}\n        else -> throw unknownName(\"{name}\", kind)\n    }}\n",
                        arms.join("\n        ")
                    );
                }
            }
            _ => {}
        }
        Ok(out)
    }
}

/// Where a decoder's text takes the value that it decodes, which
/// [`around`] splits it at.
const MARK: &str = "\u{0}";

/// The text before and after [`MARK`] in `expression`.
fn around(expression: &str) -> (String, String) {
    let (before, after) = expression.split_once(MARK).unwrap_or((expression, ""));
    (before.to_owned(), after.to_owned())
}

/// How a lambda of one parameter applies an expression to it.
enum Lambda {
    /// A reference to the function that the expression calls, as `::encodeLatLng`.
    Reference(String),
    /// A member call on the parameter, as `.asLong()`.
    Member(String),
    /// A lambda of its own, which names its parameter.
    Block(String),
    /// The parameter itself.
    Identity,
}

/// The lambda that applies `expression`, which takes its parameter at
/// [`MARK`], to a parameter named `item` where it needs a name.
fn lambda(expression: &str, item: &str) -> Lambda {
    let identifier = |text: &str| !text.is_empty() && text.chars().all(|char| char.is_ascii_alphanumeric());
    if expression == MARK {
        return Lambda::Identity;
    }
    if let Some(function) = expression.strip_suffix(&format!("({MARK})"))
        && identifier(function)
    {
        return Lambda::Reference(format!("::{function}"));
    }
    if let Some(member) = expression.strip_prefix(MARK)
        && let Some(name) = member.strip_prefix('.').and_then(|member| member.strip_suffix("()"))
        && identifier(name)
    {
        return Lambda::Member(member.to_owned());
    }
    Lambda::Block(format!("{{ {item} -> {} }}", expression.replace(MARK, item)))
}

/// A call of the native module's function `name` with `args`.
struct Call<'c> {
    name: &'c str,
    args: &'c [String],
}

impl Call<'_> {
    /// The statement of a function's body, at its indent, that holds the
    /// call, under its error's mapping, between `prefix` and `suffix`: on
    /// one line, or with the call's arguments each on a line of its own
    /// where the line would be longer than [`super::MAX_LINE`].
    fn place(&self, prefix: &str, suffix: &str) -> String {
        let indent = 8;
        let line = format!("{prefix}call {{ library.{}({}) }}{suffix}", self.name, self.args.join(", "));
        let first = line.lines().next().unwrap_or_default();
        if indent + first.len() <= super::MAX_LINE && !self.args.iter().any(|arg| arg.contains('\n')) {
            return line;
        }
        let pad = " ".repeat(indent);
        let call = wrap(&format!("library.{}(", self.name), self.args, ")", indent + 4);
        format!("{prefix}call {{\n{pad}    {call}\n{pad}}}{suffix}")
    }
}

/// The codecs of `ErrorKind`, each kind as its kebab-case string, as the
/// native module's errors and records name it.
fn error_kind_codecs() -> String {
    let mut kinds: Vec<(String, String)> = Status::ALL
        .into_iter()
        .filter(|status| *status != Status::Ok)
        .map(|status| (kind_entry(status.name()), ts_names::kebab(&snake(status.name()))))
        .collect();
    kinds.push(("STREAM_OVERFLOW".to_owned(), "stream-overflow".to_owned()));
    let encodes: Vec<String> = kinds.iter().map(|(entry, kind)| format!("ErrorKind.{entry} -> \"{kind}\"")).collect();
    let decodes: Vec<String> = kinds.iter().map(|(entry, kind)| format!("\"{kind}\" -> ErrorKind.{entry}")).collect();
    format!(
        "\ninternal fun encodeErrorKind(value: ErrorKind): JsAny =\n    jsString(\n        when (value) {{\n            {}\n        }},\n    )\n\n/** The error kind that the native module names [name], if any. */\ninternal fun errorKindOf(name: String): ErrorKind? =\n    when (name) {{\n        {}\n        else -> null\n    }}\n\ninternal fun decodeErrorKind(value: JsAny?): ErrorKind =\n    value.asString().let {{ errorKindOf(it) ?: throw unknownName(\"ErrorKind\", it) }}\n",
        encodes.join("\n            "),
        decodes.join("\n        ")
    )
}

/// The external declaration's name of the native module's parameter of
/// TypeScript's name `name`.
fn external_param(name: &str) -> String {
    names::member(name.trim_end_matches('_'))
}

/// The JavaScript value of `value`, of `prim`.
fn encode_prim(prim: Prim, value: &str) -> String {
    match prim {
        Prim::Bool => format!("jsBoolean({value})"),
        Prim::F64 => format!("jsNumber({value})"),
        Prim::U64 | Prim::I64 => format!("jsBigInt({value})"),
        Prim::U8 | Prim::U16 | Prim::U32 | Prim::I8 | Prim::I16 | Prim::I32 | Prim::F32 | Prim::Usize => {
            format!("jsNumber({value}.toDouble())")
        }
    }
}

/// The name of the web runtime's decoder of `prim`, after `as`.
fn decode_prim(prim: Prim) -> &'static str {
    match prim {
        Prim::Bool => "Boolean",
        Prim::U8 => "UByte",
        Prim::U16 => "UShort",
        Prim::U32 => "UInt",
        Prim::U64 => "ULong",
        Prim::Usize => "Size",
        Prim::I8 => "Byte",
        Prim::I16 => "Short",
        Prim::I32 => "Int",
        Prim::I64 => "Long",
        Prim::F32 => "Float",
        Prim::F64 => "Double",
    }
}

/// A file of the browser source set: the header, the package, the imports
/// that `body` uses and `body`.
fn web_file(body: &str) -> String {
    let mut imports = Vec::new();
    for (name, import) in [
        ("JsAny", "kotlin.js.JsAny"),
        ("JsonElement", "kotlinx.serialization.json.JsonElement"),
        ("JsonNull", "kotlinx.serialization.json.JsonNull"),
        ("Promise<", "kotlin.js.Promise"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lambda_takes_the_shortest_form_of_its_expression() {
        let cases = [
            (format!("decodeLatLng({MARK})"), "::decodeLatLng"),
            (format!("{MARK}.asLong()"), ".asLong()"),
            (MARK.to_owned(), "it"),
            (format!("jsNumber({MARK}.toDouble())"), "{ item -> jsNumber(item.toDouble()) }"),
        ];
        for (expression, expected) in cases {
            let form = match lambda(&expression, "item") {
                Lambda::Reference(text) | Lambda::Member(text) | Lambda::Block(text) => text,
                Lambda::Identity => "it".to_owned(),
            };
            assert_eq!(form, expected);
        }
    }

    #[test]
    fn a_long_call_puts_each_argument_on_a_line_of_its_own() {
        let short = ["map.handle.js".to_owned()];
        assert_eq!(
            Call { name: "mapGetCamera", args: &short }.place("", ".settle(completion) { }"),
            "call { library.mapGetCamera(map.handle.js) }.settle(completion) { }"
        );
        let long: Vec<String> = (0..8).map(|index| format!("encodeArgumentNumber{index}(argument)")).collect();
        let placed = Call { name: "mapUpdateCamera", args: &long }.place("return ", "");
        assert!(placed.starts_with("return call {\n            library.mapUpdateCamera(\n"), "{placed}");
        assert!(placed.ends_with("\n        }"), "{placed}");
    }
}
