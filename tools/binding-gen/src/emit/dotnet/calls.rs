//! The model's functions in C#: each public method, which converts its
//! arguments in a `NativeScope`, calls the library's function through its
//! `[LibraryImport]` and converts what it gives back, and the import.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use mln_ffi_model::c;
use mln_ffi_model::schema::{Execution, Field, Function, Overflow, Pass, Role, TypeDef, TypeKind, TypeRef};

use super::c_abi::{self, Place, Returns, Signature, ValueCount};
use super::docs::Extra;
use super::values::Way;
use super::{Emitter, names};

/// The locals that conversions name, which no parameter may.
const RESERVED: &[&str] = &["scope", "raw"];

/// A .NET parameter of a method.
struct Param {
    ty: String,
    name: String,
    default: Option<&'static str>,
}

/// How a function's result reaches its caller.
enum Shape<'a> {
    /// Nothing, or a value that the body returns.
    Value,
    /// A task that the completion ends, of the completion's value.
    Completion(Option<&'a TypeRef>),
    /// An object at once, ready once the completion ends.
    Started(&'a TypeRef),
    /// The stream of a callback's calls, which the registration of
    /// `registration` starts.
    Stream { registration: &'a str, callback: String },
}

impl Emitter<'_, '_> {
    /// The `[LibraryImport]` of C function `name` of `signature`.
    pub(super) fn import(&self, name: &str, signature: &Signature) -> Result<String, String> {
        let returns = match &signature.returns {
            Returns::Status => "int".to_owned(),
            Returns::Void => "void".to_owned(),
            Returns::Value(ty) => self.raw(ty)?,
        };
        let mut params = Vec::new();
        for member in &signature.params {
            // A C `bool` crosses as one byte, which the import says.
            let ty = self.raw(&member.ty)?;
            let marshal = if ty == "bool" { "[MarshalAs(UnmanagedType.U1)] " } else { "" };
            params.push(format!("{marshal}{ty} {}", names::camel(&member.name)));
        }
        let attribute = if returns == "bool" { "    [return: MarshalAs(UnmanagedType.U1)]\n" } else { "" };
        Ok(format!(
            "    [LibraryImport(Library.Name)]\n{attribute}    internal static partial {returns} {name}({});\n",
            params.join(", ")
        ))
    }

    /// The import of `function`.
    pub(super) fn native_function(&self, function: &Function) -> Result<String, String> {
        self.import(&function.c, &c_abi::signature(self.model, function)?)
    }

    /// The local of the generated body named `name`, prefixed where a
    /// parameter of `params` takes the name.
    fn local(params: &[Param], name: &str) -> String {
        if params.iter().any(|param| param.name == name) {
            format!("native{}", names::pascal(name))
        } else {
            name.to_owned()
        }
    }

    /// How `function`'s result reaches its caller.
    fn result_shape<'f>(&self, function: &'f Function) -> Result<Shape<'f>, String> {
        if function.stream_name.is_some() {
            for param in &function.params {
                if let TypeRef::Ref(id) = &param.ty
                    && let TypeKind::Registration { callback, .. } = &self.model.ty(id)?.kind
                    && self.streamed(callback)?
                {
                    return Ok(Shape::Stream { registration: id, callback: callback.clone() });
                }
            }
            return Err(format!("`{}` names a stream, but takes no registration of a stream's callback", function.id));
        }
        Ok(match &function.result {
            Some(TypeRef::Completion(value)) => Shape::Completion(value.as_deref()),
            Some(TypeRef::Started(object)) => Shape::Started(object),
            _ => Shape::Value,
        })
    }

    /// The .NET return type of `function`.
    fn returns(&self, function: &Function, shape: &Shape<'_>) -> Result<String, String> {
        Ok(match shape {
            Shape::Completion(None) => "Task".to_owned(),
            Shape::Completion(Some(value)) => format!("Task<{}>", self.cs(value)?),
            Shape::Started(object) => format!("Started<{}>", self.cs(object)?),
            Shape::Stream { callback, .. } => {
                let callback = self.model.ty(callback)?;
                let TypeKind::Callback { stream: Some(stream), .. } = &callback.kind else {
                    return Err(format!("`{}` has no stream", callback.id));
                };
                format!("EventStream<{}>", names::ty(&stream.item))
            }
            Shape::Value => match &function.result {
                None => "void".to_owned(),
                Some(ty) => self.cs(ty)?,
            },
        })
    }

    /// The .NET parameters of `function`: its own, but a stream's
    /// registration, whose fields take its place, and a cancellation token
    /// for a task. A trailing optional value or options type that has every
    /// default defaults to none.
    fn params(&self, function: &Function, shape: &Shape<'_>) -> Result<Vec<Param>, String> {
        let mut params = Vec::new();
        for param in &function.params {
            if let (Shape::Stream { registration, .. }, TypeRef::Ref(id)) = (shape, &param.ty)
                && id == registration
            {
                let TypeKind::Registration { fields, .. } = &self.model.ty(id)?.kind else { continue };
                for field in fields {
                    params.push(Param { ty: self.field_type(field)?, name: names::camel(&field.name), default: None });
                }
                continue;
            }
            let ty = self.cs(&param.ty)?;
            let (ty, default) = match &param.ty {
                TypeRef::Optional(_) => (ty, Some("null")),
                TypeRef::Ref(id)
                    if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) && self.defaults(id)? =>
                {
                    (format!("{ty}?"), Some("null"))
                }
                _ => (ty, None),
            };
            params.push(Param { ty, name: names::camel(&param.name), default });
        }
        // Only a trailing run of parameters may default.
        let mut trailing = true;
        for param in params.iter_mut().rev() {
            if param.default.is_none() {
                trailing = false;
            } else if !trailing {
                param.default = None;
            }
        }
        if let Some(param) = params.iter().find(|param| RESERVED.contains(&param.name.as_str())) {
            return Err(format!(
                "`{}`'s parameter `{}` takes a name that the binding's conversions use",
                function.id, param.name
            ));
        }
        if matches!(shape, Shape::Completion(_) | Shape::Started(_)) {
            params.push(Param {
                ty: "CancellationToken".to_owned(),
                name: "cancellationToken".to_owned(),
                default: Some("default"),
            });
        }
        Ok(params)
    }

    /// The doc comment of `function`, with its errors and platforms.
    fn function_doc(&self, function: &Function, shape: &Shape<'_>, indent: usize) -> String {
        let mut params: Vec<&str> = function.params.iter().map(|param| param.name.as_str()).collect();
        let mut notes = Vec::new();
        match shape {
            Shape::Completion(_) => {
                params.push("cancellation_token");
                notes.push(
                    "The task ends once the library has finished the call. `cancellation_token` ends the wait for it, \
                     not the call."
                        .to_owned(),
                );
            }
            Shape::Started(_) => {
                params.push("cancellation_token");
                notes.push(
                    "The object is the caller's at once, and awaiting the result waits until it's ready. \
                     `cancellation_token` ends the wait, not the call."
                        .to_owned(),
                );
            }
            Shape::Stream { registration, .. } => {
                if let Ok(TypeKind::Registration { fields, .. }) = self.model.ty(registration).map(|def| &def.kind) {
                    params.extend(fields.iter().map(|field| field.name.as_str()));
                }
                notes.push(
                    "The stream holds the library's calls until a thread of yours reads them. Disposing it revokes \
                     the registration, as a later one does."
                        .to_owned(),
                );
            }
            Shape::Value => {}
        }
        let consumed: Vec<String> = function
            .params
            .iter()
            .filter(|param| param.pass == Pass::Consumed)
            .map(|param| format!("`{}`", param.name))
            .collect();
        if !consumed.is_empty() {
            notes.push(format!(
                "The call takes {}, which needn't be disposed after it succeeds.",
                super::super::text::join_and(&consumed)
            ));
        }
        if function.consumes || function.retires {
            notes.push("The call ends the object once it succeeds.".to_owned());
        }
        let extra = Extra {
            errors: &function.errors,
            completion_errors: &function.completion_errors,
            notes,
            platforms: function.platforms.as_deref(),
            params,
            param_docs: Vec::new(),
        };
        self.doc(&function.doc, &extra, indent)
    }

    /// The C# of `function` at `indent`: a method of its object, a static
    /// method of its module's class, or its object's constructor.
    pub(super) fn function(&self, function: &Function, indent: usize) -> Result<String, String> {
        let signature = c_abi::signature(self.model, function)?;
        let shape = self.result_shape(function)?;
        let params = self.params(function, &shape)?;
        let returns = self.returns(function, &shape)?;
        let pad = " ".repeat(indent);
        let declared: Vec<String> = params
            .iter()
            .map(|param| match param.default {
                Some(default) => format!("{} {} = {default}", param.ty, param.name),
                None => format!("{} {}", param.ty, param.name),
            })
            .collect();
        let mut source = self.function_doc(function, &shape, indent);
        let is_static = function.owner.is_none() || function.role == Role::Constructor;
        // Returned directly in C: an infallible free function of no
        // parameters.
        if let Returns::Value(_) = signature.returns {
            let result = function.result.as_ref().ok_or_else(|| format!("`{}` returns nothing", function.id))?;
            let value = self.decode(result, &format!("NativeMethods.{}()", function.c))?;
            let _ =
                writeln!(source, "{pad}public static unsafe {returns} {}() => {value};", Self::function_name(function));
            return Ok(source);
        }
        let body = self.body(function, &signature, &shape, &params, indent + 4, self.sole_constructor(function))?;
        if self.sole_constructor(function) {
            let owner = function.owner.as_deref().ok_or_else(|| format!("`{}` constructs nothing", function.id))?;
            let class = names::ty(owner);
            let args: Vec<&str> = params.iter().map(|param| param.name.as_str()).collect();
            let _ = write!(
                source,
                "{pad}public {class}({})\n{pad}    : this(ObjectHandle.Own(New({})))\n{pad}{{\n{pad}}}\n\n",
                declared.join(", "),
                args.join(", ")
            );
            let plain: Vec<String> = params.iter().map(|param| format!("{} {}", param.ty, param.name)).collect();
            let _ =
                write!(source, "{pad}private static unsafe ulong New({})\n{pad}{{\n{body}{pad}}}\n", plain.join(", "));
            return Ok(source);
        }
        let modifier = if is_static { "static unsafe" } else { "unsafe" };
        let head = format!("{pad}public {modifier} {returns} {}(", Self::function_name(function));
        let line = format!("{head}{})", declared.join(", "));
        if line.len() <= 100 {
            source.push_str(&line);
        } else {
            let _ = write!(source, "{head}\n{pad}    {})", declared.join(&format!(",\n{pad}    ")));
        }
        let _ = write!(source, "\n{pad}{{\n{body}{pad}}}\n");
        Ok(source)
    }

    /// The statements of `function`'s method, at `indent`, which return the
    /// raw handle for a `constructor`.
    #[expect(clippy::too_many_lines, reason = "one function's body, in the order that it runs")]
    fn body(
        &self,
        function: &Function,
        signature: &Signature,
        shape: &Shape<'_>,
        params: &[Param],
        indent: usize,
        constructor: bool,
    ) -> Result<String, String> {
        let pad = " ".repeat(indent);
        let local = |name: &str| Self::local(params, name);
        let (diagnostic, status, call, result, has, stream) =
            (local("diagnostic"), local("status"), local("call"), local("result"), local("hasResult"), local("stream"));
        let mut out = String::new();
        let mut line = |text: &str| {
            if text.is_empty() {
                out.push('\n');
            } else {
                for part in text.lines() {
                    let _ = writeln!(out, "{pad}{part}");
                }
            }
        };
        line("using var scope = new NativeScope();");
        line(&format!("mln_diagnostic {diagnostic};"));
        line(&format!("Diagnostics.Prepare(&{diagnostic});"));
        // The expressions of the C function's parameters, by name.
        let mut args: BTreeMap<String, String> = BTreeMap::new();
        args.insert("out_diagnostic".to_owned(), format!("&{diagnostic}"));
        if let Some(owner) = &function.owner
            && function.role != Role::Constructor
        {
            args.insert(c_abi::receiver(self.model.ty(owner)?)?.to_owned(), "scope.Object(Handle)".to_owned());
        }
        for param in &function.params {
            let name = names::camel(&param.name);
            match &param.ty {
                TypeRef::List(item) => {
                    let count = param
                        .c_count
                        .as_deref()
                        .ok_or_else(|| format!("`{}.{}` has no C count", function.id, param.name))?;
                    let encode = self.encode(item, "item", Place::Field)?;
                    let items = format!("{}Items", name.trim_start_matches('@'));
                    let counted = format!("{}Count", name.trim_start_matches('@'));
                    line(&format!(
                        "var {items} = scope.List({name}, static (scope, item) => {encode}, out nuint {counted});"
                    ));
                    args.insert(param.name.clone(), items);
                    args.insert(count.to_owned(), counted);
                }
                TypeRef::Bytes => {
                    let count = param
                        .c_count
                        .as_deref()
                        .ok_or_else(|| format!("`{}.{}` has no C count", function.id, param.name))?;
                    let items = format!("{}Items", name.trim_start_matches('@'));
                    let counted = format!("{}Count", name.trim_start_matches('@'));
                    line(&format!("var {items} = scope.Bytes({name}, out nuint {counted});"));
                    args.insert(param.name.clone(), items);
                    args.insert(count.to_owned(), counted);
                }
                TypeRef::Ref(id) if matches!(shape, Shape::Stream { registration, .. } if registration == id) => {
                    args.insert(param.name.clone(), "&raw".to_owned());
                }
                TypeRef::Ref(id)
                    if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) && self.defaults(id)? =>
                {
                    let ty = names::ty(id);
                    let value = format!("{name} ?? new {ty}()");
                    args.insert(param.name.clone(), self.encode(&param.ty, &value, Place::Param)?);
                }
                ty => {
                    args.insert(param.name.clone(), self.encode(ty, &name, Place::Param)?);
                }
            }
        }
        // The call's completion, stream and result.
        match shape {
            Shape::Completion(value) => {
                let decoder = match value {
                    None => "static result => null".to_owned(),
                    Some(value) => format!("static result => {}", self.completion_decode(value)?),
                };
                let ty = match value {
                    None => "object?".to_owned(),
                    Some(value) => self.cs(value)?,
                };
                line(&wrap(
                    &format!("var {call} = new PendingCall<{ty}>("),
                    &[decoder, "cancellationToken".to_owned()],
                    ");",
                    indent,
                ));
                args.insert("completion".to_owned(), format!("scope.Completion({call})"));
            }
            Shape::Started(_) => {
                line(&format!("var {call} = new PendingCall<object?>(static result => null, cancellationToken);"));
                args.insert("completion".to_owned(), format!("scope.Completion({call})"));
                line(&format!("ulong {result};"));
                let word = c_abi::result_word(self.model, function)?;
                args.insert(c_abi::out(word), format!("&{result}"));
            }
            Shape::Stream { registration, callback } => {
                let callback = self.model.ty(callback)?;
                let TypeKind::Callback { stream: Some(spec), .. } = &callback.kind else {
                    return Err(format!("`{}` has no stream", callback.id));
                };
                let item = names::ty(&spec.item);
                let overflow = match spec.overflow {
                    Overflow::DropOldest => "DropOldest",
                    Overflow::DropNewest => "DropNewest",
                    Overflow::Fail => "Fail",
                };
                let discard = self.discard(callback, &spec.item)?;
                line(&format!(
                    "var {stream} = new EventStream<{item}>({}, StreamOverflow.{overflow}, {discard});",
                    spec.capacity
                ));
                let def = self.model.ty(registration)?;
                let raw_name = &def.c.name;
                line(&format!("var raw = new {raw_name} {{ size = (uint)sizeof({raw_name}) }};"));
                line(&format!("raw.callback = &Trampolines.{};", callback.c.name));
                line(&format!("raw.user_data = scope.UserData({stream}.Input);"));
                line("raw.release_user_data = &UserData.Release;");
                let TypeKind::Registration { fields, .. } = &def.kind else {
                    return Err(format!("`{registration}` is no registration"));
                };
                for field in fields {
                    let encoded = self.field_encode(def, field, &names::camel(&field.name), true)?;
                    for statement in encoded.lines() {
                        line(statement.trim_start());
                    }
                }
                if signature.params.iter().any(|member| member.name == "completion") {
                    line(&format!(
                        "var {call} = new PendingCall<object?>(static result => null, CancellationToken.None);"
                    ));
                    args.insert("completion".to_owned(), format!("scope.Completion({call})"));
                }
            }
            Shape::Value => {}
        }
        let lent = c_abi::lent_result(self.model, function);
        let text = c_abi::returned_text(function);
        // The out parameters of the result, and its .NET value.
        let mut value = None;
        if let (Shape::Value, Some(ty)) = (shape, &function.result) {
            if let Some(word) = text {
                args.insert(format!("out_{word}"), "text".to_owned());
                args.insert(format!("{word}_capacity"), format!("{}.Length", local("buffer")));
                args.insert(format!("out_{word}_length"), format!("&{}", local("length")));
                let _ = ty;
            } else {
                let word = c_abi::result_word(self.model, function)?;
                let (inner, optional) = match ty {
                    TypeRef::Optional(inner) => (&**inner, true),
                    ty => (ty, false),
                };
                match inner {
                    TypeRef::List(item) if function.result_len.is_some() => {
                        let input = function.result_len.as_deref().unwrap_or_default();
                        let count = format!("{}Count", names::camel(input).trim_start_matches('@'));
                        let raw = self.raw(&c_abi::value(self.model, item, Place::Field)?)?;
                        line(&format!("var {result} = ({raw}*)scope.Alloc({count} * (nuint)sizeof({raw}));"));
                        args.insert(c_abi::out(word), result.clone());
                        value = Some(self.list_decode(item, &result, &count, None)?);
                    }
                    TypeRef::List(item) => {
                        let TypeRef::Ref(id) = &**item else {
                            return Err(format!("`{}` returns a list of {item:?}, which has no view", function.id));
                        };
                        let list =
                            self.model.ty(id)?.c.list.clone().ok_or_else(|| format!("`{id}` has no C list view"))?;
                        line(&format!("var {result} = new {list} {{ size = (uint)sizeof({list}) }};"));
                        args.insert(c_abi::out(word), format!("&{result}"));
                        value = Some(self.list_decode(
                            item,
                            &format!("{result}.items"),
                            &format!("{result}.count"),
                            Some(&format!("{result}.item_size")),
                        )?);
                    }
                    inner => {
                        let raw = match inner {
                            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                                self.model.ty(id)?.c.name.clone()
                            }
                            inner => self.raw(&c_abi::value(self.model, inner, Place::Field)?)?,
                        };
                        // The library checks the size of a sized struct that it fills.
                        let sized = match inner {
                            TypeRef::Ref(id) => matches!(
                                self.model.ty(id)?.kind,
                                TypeKind::Record { sized: true, .. }
                                    | TypeKind::Options { sized: true, .. }
                                    | TypeKind::Union { sized: true, .. }
                            ),
                            _ => false,
                        };
                        if sized {
                            line(&format!("var {result} = new {raw} {{ size = (uint)sizeof({raw}) }};"));
                        } else {
                            line(&format!("{raw} {result};"));
                        }
                        args.insert(c_abi::out(word), format!("&{result}"));
                        let decoded = match inner {
                            // A constructor's handle becomes the object that it constructs.
                            TypeRef::Ref(id)
                                if constructor && matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) =>
                            {
                                result.clone()
                            }
                            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Object { .. }) => {
                                let method = if optional { "OptionalOwn" } else { "Own" };
                                format!("Objects.{method}({result}, static handle => new {}(handle))", names::ty(id))
                            }
                            TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                                if !self.codec(id, Way::Decode) {
                                    return Err(format!("no decoding of `{id}`"));
                                }
                                format!("Codec.Decode({result})")
                            }
                            inner if optional && c_abi::holds_none(self.model, inner)? => self.decode(ty, &result)?,
                            inner => self.decode(inner, &result)?,
                        };
                        if optional && !c_abi::holds_none(self.model, inner)? {
                            line(&format!("bool {has};"));
                            args.insert(c::has(word), format!("&{has}"));
                            value = Some(format!("{has} ? {decoded} : null"));
                        } else {
                            value = Some(decoded);
                        }
                    }
                }
            }
        }
        let mut call_args = Vec::new();
        for member in &signature.params {
            let arg = args
                .remove(&member.name)
                .ok_or_else(|| format!("`{}`: no .NET argument for C's `{}`", function.id, member.name))?;
            call_args.push(arg);
        }
        let invocation = format!("NativeMethods.{}({})", function.c, call_args.join(", "));
        // What follows a call that succeeded: the scope's user data are the
        // library's, and consumed objects are no one's.
        let mut after = Vec::new();
        if !matches!(shape, Shape::Value)
            || function.params.iter().any(|param| self.holds_user_data(&param.ty, &mut Vec::new()))
        {
            after.push("scope.Commit();".to_owned());
        }
        if function.role == Role::Release || function.consumes || function.retires {
            after.push("Handle.Retire();".to_owned());
        }
        for param in function.params.iter().filter(|param| param.pass == Pass::Consumed) {
            let name = names::camel(&param.name);
            let optional = matches!(param.ty, TypeRef::Optional(_));
            after.push(if optional { format!("{name}?.Handle.Retire();") } else { format!("{name}.Handle.Retire();") });
        }
        if let Some(word) = text {
            let (buffer, length) = (local("buffer"), local("length"));
            let optional = matches!(function.result, Some(TypeRef::Optional(_)));
            let decoded = match (text_kind(function), optional) {
                (TextKind::Json, _) => format!("JsonNode.Parse(Text.Decode({buffer}, {length}))"),
                (TextKind::Text, true) => format!("{length} == 0 ? null : Text.Decode({buffer}, {length})"),
                (TextKind::Text, false) => format!("Text.Decode({buffer}, {length})"),
            };
            let invocation = invocation.replace(&format!("{buffer}.Length"), &format!("(nuint){buffer}.Length"));
            let _ = word;
            line(&format!("var {buffer} = new byte[256];"));
            line("while (true)\n{");
            line(&format!(
                "    nuint {length};\n    int {status};\n    fixed (byte* text = {buffer})\n    {{\n        {status} = {invocation};\n    }}\n"
            ));
            line(&format!("    Diagnostics.Check({status}, &{diagnostic});"));
            for statement in &after {
                line(&format!("    {statement}"));
            }
            line(&format!("    if ({length} < (nuint){buffer}.Length)\n    {{\n        return {decoded};\n    }}\n"));
            line(&format!("    {buffer} = new byte[checked((int){length} + 1)];\n}}"));
            return Ok(out);
        }
        // A revocable stream's registration goes through Registrations' lock,
        // which notes it as the latest of its revocation's key.
        let revocation = match shape {
            Shape::Stream { registration, .. } => self.revoke(function, registration)?,
            _ => None,
        };
        let lock = match &revocation {
            Some(revocation) => {
                if revocation.receiver {
                    line("ulong handle = Handle.Value;");
                }
                Some("Registrations.Gate")
            }
            None if lent && function.owner.is_some() => Some("Handle"),
            None => None,
        };
        let inner_pad = if lock.is_some() { "    " } else { "" };
        if let Some(lock) = lock {
            line(&format!("lock ({lock})\n{{"));
        }
        line(&wrap(&format!("{inner_pad}int {status} = NativeMethods.{}(", function.c), &call_args, ");", indent));
        line(&format!("{inner_pad}Diagnostics.Check({status}, &{diagnostic});"));
        for statement in &after {
            line(&format!("{inner_pad}{statement}"));
        }
        match shape {
            Shape::Value => {
                if let Some(value) = value {
                    line(&format!("{inner_pad}return {value};"));
                }
            }
            Shape::Completion(_) => line(&format!("return {call}.Task;")),
            Shape::Started(object) => {
                let class = self.cs(object)?;
                line(&format!(
                    "return new Started<{class}>(Objects.Own({result}, static handle => new {class}(handle)), {call}.Task);"
                ));
            }
            Shape::Stream { .. } => {
                match &revocation {
                    Some(revocation) => {
                        let receiver = if revocation.receiver { ", handle" } else { "" };
                        let args = [
                            format!("Registrations.Note(\"{}\"{receiver})", revocation.function),
                            revocation.action.clone(),
                        ];
                        line(&wrap(&format!("    {stream}.Start("), &args, ");", indent));
                        line("}");
                    }
                    None => line(&format!("{stream}.Start(default, null);")),
                }
                if args_had_completion(signature) {
                    line(&format!("{stream}.Watch({call}.Task);"));
                }
                line(&format!("return {stream};"));
            }
        }
        if lock.is_some() && revocation.is_none() {
            line("}");
        }
        Ok(without_unused_scope(out))
    }

    /// Whether a value of `ty` holds user data that a call hands the library:
    /// a wake or a synchronous callback's registration.
    fn holds_user_data(&self, ty: &TypeRef, seen: &mut Vec<String>) -> bool {
        match ty {
            TypeRef::Wake => true,
            TypeRef::Optional(inner) | TypeRef::List(inner) => self.holds_user_data(inner, seen),
            TypeRef::Ref(id) if !seen.contains(id) => {
                seen.push(id.clone());
                match self.model.ty(id).map(|def| &def.kind) {
                    Ok(TypeKind::Registration { .. }) => true,
                    Ok(TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) => {
                        fields.iter().any(|field| self.holds_user_data(&field.ty, seen))
                    }
                    Ok(TypeKind::Union { variants, .. }) => variants
                        .iter()
                        .filter_map(|variant| variant.payload.as_ref())
                        .any(|payload| self.holds_user_data(payload, seen)),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    /// The .NET value of a completion's value of `ty`, from its C result,
    /// `result`.
    fn completion_decode(&self, ty: &TypeRef) -> Result<String, String> {
        let value = c_abi::completion_value(self.model, ty)?;
        let raw = self.raw(&value.item)?;
        Ok(match (value.count, ty) {
            (ValueCount::List, TypeRef::Bytes) => "Lists.Bytes((byte*)result->value, result->value_count)".to_owned(),
            (ValueCount::List, TypeRef::List(item)) => {
                let decode = self.decode(item, "item")?;
                format!(
                    "Lists.Decode<{raw}, {}>(result->value, result->value_count, result->value_size, static item => {decode})",
                    self.cs(item)?
                )
            }
            (ValueCount::Optional, TypeRef::Optional(inner)) => {
                let one = self.decode(inner, &format!("Lists.Read<{raw}>(result->value, result->value_size)"))?;
                format!("result->value == null ? null : {one}")
            }
            (ValueCount::One, ty) => {
                self.decode(ty, &format!("Lists.Read<{raw}>(result->value, result->value_size)"))?
            }
            _ => return Err(format!("no .NET form for a completion of {ty:?}")),
        })
    }

    /// The action that gives back what a dropped item of `item` holds: the
    /// objects that the callback gave, or `null`.
    fn discard(&self, callback: &TypeDef, item: &str) -> Result<String, String> {
        let TypeKind::Callback { params, .. } = &callback.kind else { return Ok("null".to_owned()) };
        let def = self.model.ty(item)?;
        let (TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. }) = &def.kind else {
            return Ok("null".to_owned());
        };
        let owned: Vec<&Field> = fields
            .iter()
            .filter(|field| {
                params.iter().any(|param| {
                    param.name == field.name
                        && param.pass == Pass::Owned
                        && matches!(&param.ty, TypeRef::Ref(id) if matches!(self.model.ty(id).map(|def| &def.kind), Ok(TypeKind::Object { .. })))
                })
            })
            .collect();
        Ok(match owned.as_slice() {
            [] => "null".to_owned(),
            [field] => format!("static item => item.{}.Dispose()", Self::member(def, &field.name)),
            fields => {
                let calls: Vec<String> =
                    fields.iter().map(|field| format!("item.{}.Dispose();", Self::member(def, &field.name))).collect();
                format!("static item =>\n{{\n    {}\n}}", calls.join("\n    "))
            }
        })
    }

    /// How stream function `function`'s registration of `registration` is
    /// revoked, ignoring a failure, as the object may be gone, or none for a
    /// registration that lasts as long as its object.
    fn revoke(&self, function: &Function, registration: &str) -> Result<Option<Revocation>, String> {
        let TypeKind::Registration { revoke, .. } = &self.model.ty(registration)?.kind else {
            return Err(format!("`{registration}` is no registration"));
        };
        // A registration without a revoke lasts as long as its object.
        let Some(revoke) = revoke.as_deref() else { return Ok(None) };
        let revoke = self
            .api()
            .functions
            .iter()
            .find(|other| other.id == revoke)
            .ok_or_else(|| format!("`{registration}`'s revoke `{revoke}` is no function"))?;
        let signature = c_abi::signature(self.model, revoke)?;
        let mut args = Vec::new();
        let mut receiver = false;
        for member in &signature.params {
            if member.name == "completion" || member.name == "out_diagnostic" {
                args.push("null".to_owned());
            } else if revoke.owner.is_some()
                && revoke.owner == function.owner
                && Some(member.name.as_str())
                    == self
                        .model
                        .ty(revoke.owner.as_deref().unwrap_or_default())
                        .ok()
                        .and_then(|def| def.c.receiver.as_deref())
            {
                // The handle's value, not the object, so that the
                // registration doesn't keep the object reachable.
                receiver = true;
                args.push("handle".to_owned());
            } else {
                return Err(format!("`{}` takes `{}`, which a revoke can't give", revoke.id, member.name));
            }
        }
        if !matches!(signature.returns, Returns::Status) {
            return Err(format!("`{}` returns no status", revoke.id));
        }
        if revoke.execution != Execution::Command && signature.params.iter().any(|member| member.name == "completion") {
            return Err(format!("`{}` needs a completion, which a revoke can't wait for", revoke.id));
        }
        Ok(Some(Revocation {
            function: revoke.c.clone(),
            receiver,
            action: format!("() => _ = NativeMethods.{}({})", revoke.c, args.join(", ")),
        }))
    }
}

/// How a stream's registration is revoked.
struct Revocation {
    /// The C function that revokes it.
    function: String,
    /// Whether that function takes the object's handle, which the call
    /// holds in `handle`.
    receiver: bool,
    /// The action that calls it.
    action: String,
}

/// `head`, `args` and `tail` as one line at `indent`, or with an argument on
/// each line where that line would be longer than 100 characters.
fn wrap(head: &str, args: &[String], tail: &str, indent: usize) -> String {
    let line = format!("{head}{}{tail}", args.join(", "));
    if indent + line.len() <= 100 && !line.contains('\n') {
        return line;
    }
    let pad = " ".repeat(head.len() - head.trim_start().len() + 4);
    let args: Vec<String> = args.iter().map(|arg| arg.replace('\n', &format!("\n{pad}"))).collect();
    format!("{head}\n{pad}{}{tail}", args.join(&format!(",\n{pad}")))
}

/// `body` without its scope, where nothing uses it.
fn without_unused_scope(body: String) -> String {
    // The declaration names it once.
    if body.matches("scope").count() > 1 {
        return body;
    }
    body.lines().filter(|line| !line.contains("using var scope = new NativeScope();")).fold(
        String::new(),
        |mut out, line| {
            let _ = writeln!(out, "{line}");
            out
        },
    )
}

/// What a function's returned text is.
enum TextKind {
    Text,
    Json,
}

fn text_kind(function: &Function) -> TextKind {
    match c_abi::returned_text(function) {
        Some("json") => TextKind::Json,
        _ => TextKind::Text,
    }
}

/// Whether `signature` takes a completion.
fn args_had_completion(signature: &Signature) -> bool {
    signature.params.iter().any(|member| member.name == "completion")
}
