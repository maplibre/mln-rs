//! The binding's calls: objects, the namespaces of free functions, each
//! function's wrapper, and the trampolines of stream callbacks.
//!
//! A wrapper encodes its arguments with an `rt.Encoder`, whose memory lives
//! until the C call returns, calls C on the calling isolate, and decodes
//! what C returns into Dart values that own their memory. A completion
//! names the isolate's delivery queue, and so does a stream callback's
//! registration, so that each runs on the isolate.

use std::fmt::Write as _;

use mln_ffi_model::schema::{
    Doc, ErrorDoc, Execution, Field, Function, Overflow, Pass, Phases, Role, Stream, TypeDef, TypeKind, TypeRef,
};

use super::docs::Extra;
use super::values::{Default, Objects};
use super::{Emitter, Item, names};
use crate::emit::c_abi::{self, CType, ModuleFunction, Place, ValueCount};
use crate::emit::text::words;

/// The names that a parameter can't take: the generated code's import
/// prefixes and the status helpers that it calls.
const RESERVED_PARAMS: &[&str] = &["rt", "c", "ffi", "convert", "typed_data"];

/// What a function's registration delivers to.
struct StreamPlan<'a> {
    stream: &'a Stream,
    revoke: Option<&'a Function>,
}

/// A wrapper's parts, as its parameters fill them.
#[derive(Default)]
struct Call {
    positional: Vec<String>,
    named: Vec<String>,
    /// The doc of each named parameter that a field gives.
    param_docs: Vec<String>,
    /// The statements before the call, which encode the arguments.
    statements: Vec<String>,
    args: Vec<String>,
    /// The statements after a call that succeeds.
    after: Vec<String>,
    /// The handles that the call retires whatever it returns.
    consumed: Vec<String>,
    names: Vec<String>,
}

impl Call {
    fn name(&mut self, function: &Function, name: &str) -> Result<(), String> {
        if RESERVED_PARAMS.contains(&name) {
            return Err(format!(
                "`{}`: the Dart binding declares `{name}` itself, so no parameter can take its name",
                function.id
            ));
        }
        if self.names.iter().any(|other| other == name) {
            return Err(format!("`{}` takes two parameters named `{name}` in Dart", function.id));
        }
        self.names.push(name.to_owned());
        Ok(())
    }
}

impl Emitter<'_, '_> {
    /// An object's class: its constructors, methods and teardown.
    pub(super) fn object(&self, def: &TypeDef, phases: Phases, statics: Option<&[&Function]>) -> Result<Item, String> {
        let name = names::ty(&def.id);
        let notes = vec![match phases {
            Phases::Two => "Its [release] or [dispose] ends it, and its collection disposes of it.".to_owned(),
            Phases::One if Self::scoped(def) => "Its [close] ends it, and so does its collection.".to_owned(),
            Phases::One if def.c.release.is_some() => "Its [release] ends it, and so does its collection.".to_owned(),
            Phases::One => "Its collection ends it.".to_owned(),
        }];
        let mut source = self.type_doc(def, notes);
        let head = format!("final class {name} implements ffi.Finalizable {{");
        let _ = writeln!(
            source,
            "{head}\n  {name}._(int handle) : _handle = rt.NativeHandle(handle) {{\n    _handle.attach(this);\n  }}\n\n  \
             final rt.NativeHandle _handle;"
        );
        let mut dump = vec![head];
        let extensions = self
            .api()
            .functions
            .iter()
            .filter(|function| function.owner.as_deref() == Some(def.id.as_str()) && function.module != def.module)
            .map(ModuleFunction::Function);
        let mut members: Vec<String> = Vec::new();
        for entry in c_abi::module_functions(self.model, &def.module).into_iter().chain(extensions) {
            let item = match entry {
                ModuleFunction::Function(function) if function.owner.as_deref() == Some(def.id.as_str()) => {
                    if self.skipped_functions.contains_key(&function.id) {
                        continue;
                    }
                    members.push(self.function_name(function).1);
                    self.function(function)?
                }
                ModuleFunction::Release(owner) if owner.id == def.id && phases == Phases::One => self.release(def)?,
                _ => continue,
            };
            source.push('\n');
            source.push_str(&item.source);
            dump.extend(item.dump);
        }
        if phases == Phases::One && def.c.release.is_some() {
            let own = if Self::scoped(def) { "close" } else { "release" };
            if members.iter().any(|member| member == own) {
                return Err(format!("`{}`: its class declares `{own}` itself", def.id));
            }
        }
        if let Some(statics) = statics {
            for function in statics {
                let item = self.function(function)?;
                source.push('\n');
                source.push_str(&item.source);
                dump.extend(item.dump);
            }
        }
        source.push_str("}\n");
        dump.push("}".to_owned());
        Ok(Item { source, dump })
    }

    /// Whether `def` is an object that a scope holds, such as a view that a
    /// method begins: a single-phase object whose release, which ends the
    /// scope, the model names.
    fn scoped(def: &TypeDef) -> bool {
        matches!(def.kind, TypeKind::Object { phases: Phases::One })
            && def.c.release.as_ref().is_some_and(|release| *release != mln_ffi_model::c::release(&def.id))
    }

    /// A single-phase object's `release`, or a scoped object's `close`.
    fn release(&self, def: &TypeDef) -> Result<Item, String> {
        let release = def.c.release.as_deref().ok_or_else(|| format!("`{}` has no C release", def.id))?;
        let what = words(&def.id);
        let scoped = Self::scoped(def);
        let member = if scoped { "close" } else { "release" };
        let summary = if scoped {
            format!("Ends the {what} now, rather than once it's collected.")
        } else {
            format!("Releases the {what} now, rather than once it's collected.")
        };
        let mut body = def.doc.sections.release.clone().unwrap_or_default();
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        let _ = write!(
            body,
            "A later call on it fails with [InvalidStateException], and a second `{member}` does nothing."
        );
        let doc = Doc { summary, body, ..Doc::default() };
        let mut source = self.doc(&doc, &Extra::default(), 2);
        let _ = writeln!(
            source,
            "  void {member}() {{\n    if (_handle.retired) return;\n    _handle.retire();\n    c.{release}(_handle.handle);\n  }}"
        );
        Ok(Item { source, dump: vec![format!("  void {member}();")] })
    }

    /// The class of `module`'s free functions, which has no type of its
    /// own.
    pub(super) fn namespace(&self, class: &str, doc: &Doc, functions: &[&Function]) -> Result<Item, String> {
        let mut source = self.doc(doc, &Extra::default(), 0);
        let head = format!("abstract final class {class} {{");
        let _ = writeln!(source, "{head}");
        let mut dump = vec![head];
        for (index, function) in functions.iter().enumerate() {
            if index > 0 {
                source.push('\n');
            }
            let item = self.function(function)?;
            source.push_str(&item.source);
            dump.extend(item.dump);
        }
        source.push_str("}\n");
        dump.push("}".to_owned());
        Ok(Item { source, dump })
    }

    /// The function that revokes registration `def`, if it names one.
    fn revoke(&self, def: &TypeDef, function: &Function) -> Result<Option<&Function>, String> {
        let TypeKind::Registration { revoke: Some(revoke), .. } = &def.kind else { return Ok(None) };
        let revoke = self
            .model
            .function(revoke)
            .ok_or_else(|| format!("`{}`'s `revoke` `{revoke}` isn't a function", def.id))?;
        if revoke.owner.is_some() && (revoke.owner != function.owner || function.role != Role::Method) {
            return Err(format!(
                "`{}`: the Dart emitter has no revocation that is a method of another object",
                function.id
            ));
        }
        if let Some(reason) = self.skipped_functions.get(&revoke.id) {
            return Err(format!("`{}`, which revokes its stream, is left out: {reason}", revoke.id));
        }
        Ok(Some(revoke))
    }

    /// The wrapper of `function`, as a member of its class.
    #[expect(clippy::too_many_lines, reason = "one pass over a function's parameters and result")]
    pub(super) fn function(&self, function: &Function) -> Result<Item, String> {
        let signature = c_abi::signature(self.model, function)?;
        let (class, member) = self.function_name(function);
        if let (c_abi::Returns::Value(_), Some(result)) = (&signature.returns, &function.result) {
            let returns = self.dart_type(result)?;
            let value = self.read(result, &format!("c.{}()", function.c), Objects::Owned)?;
            let extra = Extra { platforms: function.platforms.as_deref(), ..Extra::default() };
            let mut source = self.doc(&function.doc, &extra, 2);
            let header = format!("static {returns} {member}()");
            let _ = writeln!(source, "  {header} => {value};");
            return Ok(Item { source, dump: vec![format!("  {header};")] });
        }
        let mut call = Call::default();
        let method = function.owner.is_some() && function.role != Role::Constructor;
        if method {
            call.args.push("_handle.handle".to_owned());
        }
        let mut stream: Option<StreamPlan<'_>> = None;
        let mut notes: Vec<String> = Vec::new();
        for param in &function.params {
            let name = names::member(&param.name);
            let local = format!("${name}");
            let def = match &param.ty {
                TypeRef::Ref(id) => Some(self.model.ty(id)?),
                _ => None,
            };
            match def.map(|def| (def, &def.kind)) {
                Some((def, TypeKind::Options { sized, fields })) => {
                    if !sized {
                        return Err(format!("`{}`: no C form for unsized options `{}`", function.id, def.id));
                    }
                    let mut args = Vec::new();
                    for field in fields.iter().filter(|field| !self.supplied(&field.ty)) {
                        self.named_field(function, &mut call, field)?;
                        args.push(format!("{0}: {0}", names::member(&field.name)));
                    }
                    self.need_encode(&def.id);
                    let args = if args.is_empty() { String::new() } else { format!(", {}", args.join(", ")) };
                    call.statements.push(format!("final {local} = $e<c.{}>();", def.c.name));
                    call.statements.push(format!("_encode{}($e, {local}.ref{args});", names::pascal(&def.id)));
                    call.args.push(local);
                }
                Some((def, TypeKind::Registration { callback, fields, .. })) => {
                    let callback = self.model.ty(callback)?;
                    let TypeKind::Callback { stream: callback_stream, rules, returns, synchronous, .. } =
                        &callback.kind
                    else {
                        return Err(format!("`{}`'s callback `{}` isn't a callback", def.id, callback.id));
                    };
                    let members = c_abi::registration_members(self.model, &callback.id, *synchronous, fields)?;
                    let size = members.first().is_some_and(|member| member.name == "size");
                    call.statements.push(format!("final {local} = $e<c.{}>();", def.c.name));
                    call.statements.push("{".to_owned());
                    call.statements.push(format!("  final $out = {local}.ref;"));
                    if size {
                        call.statements.push(format!("  $out.size = ffi.sizeOf<c.{}>();", def.c.name));
                    }
                    if let Some(callback_stream) = callback_stream {
                        if stream.is_some() {
                            return Err(format!("`{}`: the Dart emitter has no function of two streams", function.id));
                        }
                        if returns.is_some() {
                            return Err(format!(
                                "`{}`: the Dart emitter has no stream callback with a result",
                                function.id
                            ));
                        }
                        let revoke = self.revoke(def, function)?;
                        stream = Some(StreamPlan { stream: callback_stream, revoke });
                        self.note(|needs| _ = needs.callbacks.insert(callback.id.clone()));
                        // The trampoline, which fails for a parameter that
                        // has no Dart form.
                        self.trampoline(callback)?;
                        call.statements.push(format!("  $out.callback = {}.nativeFunction;", callable(callback)));
                        call.statements.push("  $out.user_data = $delivery.userData;".to_owned());
                        call.statements.push("  $out.release_user_data = $delivery.release;".to_owned());
                        call.statements.push("  $out.queue = $delivery.queue;".to_owned());
                    } else if let Some(rules) = rules {
                        let rules_def = self.model.ty(rules)?;
                        call.name(function, "rules")?;
                        call.positional.push(format!("{} rules", self.dart_type(&TypeRef::Ref(rules.clone()))?));
                        call.param_docs.push(format!(
                            "The library applies `rules` itself, in place of a callback: {}",
                            self.text(&lower_first(&rules_def.doc.summary))
                        ));
                        for field in c_abi::rules_fields(self.model, &callback.id)? {
                            for line in
                                self.write_field(rules_def, &field, &format!("rules.{}", names::member(&field.name)))?
                            {
                                call.statements.push(format!("  {line}"));
                            }
                        }
                    } else {
                        return Err(format!(
                            "`{}`: the Dart emitter has no form for `{}`, which is neither a stream nor synchronous \
                             with rules",
                            function.id, callback.id
                        ));
                    }
                    for field in fields {
                        self.named_field(function, &mut call, field)?;
                        for line in self.write_field(def, field, &names::member(&field.name))? {
                            call.statements.push(format!("  {line}"));
                        }
                    }
                    call.statements.push("}".to_owned());
                    call.args.push(local);
                }
                Some((def, TypeKind::Callback { .. })) => {
                    return Err(format!(
                        "`{}`: the Dart emitter has no form for the bare callback `{}`",
                        function.id, def.id
                    ));
                }
                _ => {
                    call.name(function, &name)?;
                    let ty = self.dart_type(&param.ty)?;
                    if let TypeRef::Optional(inner) = &param.ty {
                        call.named.push(format!("{ty} {name}"));
                        self.optional_arg(&mut call, inner, &name, &local)?;
                    } else {
                        call.positional.push(format!("{ty} {name}"));
                        self.arg(&mut call, function, &param.ty, param.c_count.as_ref(), &name, &local)?;
                    }
                    if param.pass == Pass::Consumed {
                        let handle = match &param.ty {
                            TypeRef::Optional(_) => format!("{name}?._handle.retire()"),
                            _ => format!("{name}._handle.retire()"),
                        };
                        call.consumed.push(handle);
                        notes.push(format!("The call ends `{name}` whatever it returns."));
                    }
                }
            }
        }
        if function.consumes {
            call.consumed.push("_handle.retire()".to_owned());
            notes.push("The call ends this object whatever it returns.".to_owned());
        }
        if function.role == Role::Dispose {
            call.after.push("_handle.retire();".to_owned());
        }
        if function.retires {
            call.after.push("_handle.retire();".to_owned());
            notes.push("Once it succeeds, the call ends this object.".to_owned());
        }
        if function.thread_bound {
            notes.push(
                "This object belongs to the first thread that calls one of its thread-bound methods, until it's \
                 released, and a call from another thread fails with [WrongThreadException]. An isolate can move \
                 between threads, so call it from an isolate that stays on one, as Flutter's platform isolate does."
                    .to_owned(),
            );
        }
        if function.after_release {
            notes.push("It takes this object while a release or dispose of it is pending.".to_owned());
        }
        let result = match &function.result {
            _ if function.role == Role::Dispose => None,
            result => result.as_ref(),
        };
        // What the wrapper returns, and how.
        let returns: String;
        let body: String;
        let keep_alive = if method { ", keepAlive: this" } else { "" };
        let command = function.execution == Execution::Command;
        match (result, &stream) {
            (None | Some(TypeRef::Completion(None)), Some(plan)) => {
                let is_command = matches!(result, Some(TypeRef::Completion(None)));
                if is_command && !command {
                    return Err(format!(
                        "`{}`: the Dart emitter has no stream of a completion but a command's",
                        function.id
                    ));
                }
                let item = names::ty(&plan.stream.item);
                returns = format!("BoundedStream<{item}>");
                let overflow = match plan.stream.overflow {
                    Overflow::DropOldest => "dropOldest",
                    Overflow::DropNewest => "dropNewest",
                    Overflow::Fail => "fail",
                };
                let mut options = format!("capacity: {}, overflow: rt.Overflow.{overflow}", plan.stream.capacity);
                if let Some(revoke) = plan.revoke {
                    let (revoke_class, revoke_member) = self.function_name(revoke);
                    let target = if revoke.owner.is_some() {
                        revoke_member.clone()
                    } else {
                        format!("{revoke_class}.{revoke_member}")
                    };
                    let ignore = if matches!(revoke.result, Some(TypeRef::Completion(_))) { ".ignore()" } else { "" };
                    let key = if revoke.owner.is_some() {
                        format!("('{}', _handle.handle)", revoke.id)
                    } else {
                        format!("'{}'", revoke.id)
                    };
                    let revoke_fn = if ignore.is_empty() { target } else { format!("() => {target}(){ignore}") };
                    let _ = write!(options, ", revoke: {revoke_fn}, revokeKey: {key}");
                    notes.push(format!(
                        "Cancelling the stream's subscription, or dropping the stream unlistened, ends it too, and \
                         calls [{revoke_class}.{revoke_member}] unless it ended already."
                    ));
                }
                notes.insert(
                    0,
                    format!(
                        "Returns a stream of [{item}] items, which ends when the library stops sending them, as when \
                         another call takes its place."
                    ),
                );
                if is_command {
                    notes.insert(
                        1,
                        "Sends the command that registers the stream before it returns: when the command fails, the \
                         stream ends with its error after the items that wait."
                            .to_owned(),
                    );
                    call.args.push("$completion".to_owned());
                }
                notes.push(match plan.stream.overflow {
                    Overflow::Fail => format!(
                        "At most {} items wait: a stream that would hold more ends with a [StreamOverflowException] \
                         once you have the items that wait.",
                        plan.stream.capacity
                    ),
                    Overflow::DropOldest => format!(
                        "At most {} items wait: a full stream drops the oldest, and counts it in \
                         [BoundedStream.dropped].",
                        plan.stream.capacity
                    ),
                    Overflow::DropNewest => format!(
                        "At most {} items wait: a full stream drops the newest, and counts it in \
                         [BoundedStream.dropped].",
                        plan.stream.capacity
                    ),
                });
                let (open, params) = if is_command {
                    ("openCommandStream", "$e, $delivery, $completion")
                } else {
                    ("openStream", "$e, $delivery")
                };
                body = format!(
                    "rt.{open}<{item}>(({params}) {{\n{}      return {};\n    }}, {options})",
                    statements(&call.statements, 6),
                    Self::c_call(function, &call.args)
                );
            }
            (_, Some(_)) => {
                return Err(format!(
                    "`{}`: the Dart emitter has no stream callback with a result but a command's",
                    function.id
                ));
            }
            (None, None) => {
                returns = "void".to_owned();
                body = self.sync_body(function, &call, None)?;
            }
            (Some(TypeRef::Completion(value)), None) => {
                let ty = match value.as_deref() {
                    Some(value) => self.dart_type(value)?,
                    None => "void".to_owned(),
                };
                returns = format!("Future<{ty}>");
                let decode = match (value.as_deref(), function.role) {
                    (None, Role::Release) => "(_) => _handle.retire()".to_owned(),
                    (None, _) => "(_) {}".to_owned(),
                    (Some(value), _) => self.completion_decode(value)?,
                };
                call.args.push("$completion".to_owned());
                if command {
                    notes.insert(
                        0,
                        "Sends the command before it returns: await the result to learn when the command finishes, \
                         and whether it failed."
                            .to_owned(),
                    );
                }
                let ignore = if command { "..ignore()" } else { "" };
                body = format!(
                    "rt.complete<{ty}>(($e, $completion) {{\n{}      return {};\n    }}, {decode}{keep_alive}){ignore}",
                    statements(&call.statements, 6),
                    Self::c_call(function, &call.args)
                );
            }
            (Some(TypeRef::Started(object)), None) => {
                let object_name = self.dart_type(object)?;
                returns = format!("Started<{object_name}>");
                notes.insert(
                    0,
                    "Returns the new object at once, and a future of it once it's ready, which fails when the work \
                     that readies it fails."
                        .to_owned(),
                );
                call.args.push("$out".to_owned());
                call.args.push("$completion".to_owned());
                body = format!(
                    "rt.started<{object_name}>(($e, $completion, $out) {{\n{}      return {};\n    }}, \
                     {object_name}._{keep_alive})",
                    statements(&call.statements, 6),
                    Self::c_call(function, &call.args)
                );
            }
            (Some(result), None) => {
                returns = self.dart_type(result)?;
                body = self.sync_body(function, &call, Some(result))?;
                if let Some(owner) = function.owner.as_deref()
                    && c_abi::lent_result(self.model, function)
                    && c_abi::holds_handle(self.model, result)
                {
                    let _ = owner;
                    notes.push(
                        "The objects that the result holds are those of this isolate's that the library names, or \
                         null where the isolate holds none."
                            .to_owned(),
                    );
                }
            }
        }
        // The new object that a method returns is the caller's.
        let mut errors: Vec<ErrorDoc> = function.errors.clone();
        if matches!(result, Some(TypeRef::List(_))) && function.result_len.is_some() {
            errors.push(ErrorDoc {
                kind: mln_ffi_model::schema::ErrorKind::InvalidArgument,
                doc: "when the library writes another number of values than the list holds.".to_owned(),
            });
        }
        notes.extend(call.param_docs.iter().cloned());
        let extra = Extra {
            errors,
            completion_errors: &function.completion_errors,
            notes,
            platforms: function.platforms.as_deref(),
        };
        let doc = super::values::or_words(&function.doc, "Calls", &function.c);
        let mut source = self.doc(&doc, &extra, 2);
        let mut params = call.positional.join(", ");
        if !call.named.is_empty() {
            if !params.is_empty() {
                params.push_str(", ");
            }
            let _ = write!(params, "{{{}}}", call.named.join(", "));
        }
        let header = match function.role {
            Role::Constructor if matches!(function.result, Some(TypeRef::Ref(_))) => {
                let owner = function.owner.as_deref().unwrap_or_default();
                if self.unnamed_constructor(owner, function) {
                    format!("factory {class}({params})")
                } else {
                    format!("factory {class}.{member}({params})")
                }
            }
            _ if !method => format!("static {returns} {member}({params})"),
            _ => format!("{returns} {member}({params})"),
        };
        // A dispose after any teardown leaves the object as it is.
        let guard = if function.role == Role::Dispose { "    if (_handle.retired) return;\n" } else { "" };
        let _ = writeln!(source, "  {header} {{\n{guard}    return {body};\n  }}");
        Ok(Item { source, dump: vec![format!("  {header};")] })
    }

    /// Adds a named parameter for `field` of options or a registration.
    fn named_field(&self, function: &Function, call: &mut Call, field: &Field) -> Result<(), String> {
        let name = names::member(&field.name);
        call.name(function, &name)?;
        let default = self.default(&field.ty, true)?;
        call.named.push(self.named_param(&name, &field.ty, &default, false)?);
        if !field.doc.summary.is_empty() {
            call.param_docs.push(format!("`{name}`: {}", self.text(&lower_first(&field.doc.summary))));
        }
        if default == Default::Required {
            return Ok(());
        }
        Ok(())
    }

    /// Adds the C arguments of a required parameter `name` of `ty`.
    fn arg(
        &self,
        call: &mut Call,
        function: &Function,
        ty: &TypeRef,
        count: Option<&String>,
        name: &str,
        local: &str,
    ) -> Result<(), String> {
        match ty {
            TypeRef::Bytes => {
                call.args.push(format!("$e.bytes({name})"));
                call.args.push(format!("{name}.length"));
            }
            TypeRef::List(item) => {
                count.as_ref().ok_or_else(|| format!("`{}`: the list `{name}` has no C count", function.id))?;
                let native = self.native(&self.c_value(item, Place::Field)?)?;
                call.statements
                    .push(format!("final {local} = {name}.isEmpty ? ffi.nullptr : $e<{native}>({name}.length);"));
                call.statements.push(format!("for (var $i = 0; $i < {name}.length; $i++) {{"));
                for line in self.write_value(item, &format!("{name}[$i]"), &format!("{local}[$i]"))? {
                    call.statements.push(format!("  {line}"));
                }
                call.statements.push("}".to_owned());
                call.args.push(local.to_owned());
                call.args.push(format!("{name}.length"));
            }
            TypeRef::String => call.args.push(format!("$e.textView({name})")),
            TypeRef::Json => call.args.push(format!("$e.jsonView({name})")),
            TypeRef::Ref(id) => {
                let def = self.model.ty(id)?;
                match &def.kind {
                    TypeKind::Record { .. } | TypeKind::Union { .. } => {
                        call.statements.push(format!("final {local} = $e<c.{}>();", def.c.name));
                        for line in self.write_value(ty, name, &format!("{local}.ref"))? {
                            call.statements.push(line);
                        }
                        let by_pointer = matches!(self.c_value(ty, Place::Param)?, CType::Pointer { .. });
                        call.args.push(if by_pointer { local.to_owned() } else { format!("{local}.ref") });
                    }
                    _ => call.args.push(self.scalar(ty, name)?),
                }
            }
            ty => call.args.push(self.scalar(ty, name)?),
        }
        Ok(())
    }

    /// The C value of `value`, a Dart value of `ty` that C takes as an
    /// integer, float or pointer.
    fn scalar(&self, ty: &TypeRef, value: &str) -> Result<String, String> {
        Ok(match ty {
            TypeRef::Prim(_) | TypeRef::NativeId(_) | TypeRef::NativePointer => value.to_owned(),
            TypeRef::WebObject => format!("{value}.id"),
            TypeRef::ErrorKind => format!("c.statusOf({value})"),
            TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                TypeKind::Enum { .. } => format!("{value}.raw"),
                TypeKind::Newtype { .. } => format!("{value}.value"),
                TypeKind::Flags { .. } => format!("{value}.bits"),
                TypeKind::Object { .. } => format!("{value}._handle.handle"),
                _ => return Err(format!("the Dart emitter passes no `{id}` as a scalar")),
            },
            other => return Err(format!("the Dart emitter passes no {other:?} as a scalar")),
        })
    }

    /// Adds the C argument of optional parameter `name` of `inner`: its
    /// value's none, or a pointer to the value, null for none.
    fn optional_arg(&self, call: &mut Call, inner: &TypeRef, name: &str, local: &str) -> Result<(), String> {
        if c_abi::holds_none(self.model, inner)? {
            let arg = match inner {
                TypeRef::String => format!("$e.optionalTextView({name})"),
                TypeRef::Json => format!("$e.optionalJsonView({name})"),
                TypeRef::NativePointer => format!("{name} ?? ffi.nullptr"),
                TypeRef::NativeId(_) => format!("{name} ?? 0"),
                TypeRef::WebObject => format!("{name}?.id ?? 0"),
                TypeRef::Ref(id) => match &self.model.ty(id)?.kind {
                    TypeKind::Object { .. } => format!("{name}?._handle.handle ?? 0"),
                    TypeKind::Newtype { inner: TypeRef::NativePointer } => format!("{name}?.value ?? ffi.nullptr"),
                    _ => format!("{name}?.value ?? 0"),
                },
                other => return Err(format!("the Dart emitter passes no optional {other:?}")),
            };
            call.args.push(arg);
            return Ok(());
        }
        let c_item = self.c_value(inner, Place::Field)?;
        let native = self.native(&c_item)?;
        let target = match &c_item {
            CType::Named(named) if matches!(self.types.named.get(named), Some(super::ffi::Named::Struct)) => {
                format!("{local}.ref")
            }
            _ => format!("{local}.value"),
        };
        call.statements.push(format!("final {local} = {name} == null ? ffi.nullptr : $e<{native}>();"));
        call.statements.push(format!("if ({name} != null) {{"));
        for line in self.write_value(inner, name, &target)? {
            call.statements.push(format!("  {line}"));
        }
        call.statements.push("}".to_owned());
        call.args.push(local.to_owned());
        Ok(())
    }

    /// `c.<function>(args, rt.diagnostic)`.
    fn c_call(function: &Function, args: &[String]) -> String {
        let mut all = args.to_vec();
        all.push("rt.diagnostic".to_owned());
        format!("c.{}({})", function.c, all.join(", "))
    }

    /// The body of a wrapper that returns at once, with `result` its value.
    fn sync_body(&self, function: &Function, call: &Call, result: Option<&TypeRef>) -> Result<String, String> {
        let mut statements = call.statements.clone();
        let mut args = call.args.clone();
        let mut ending = None;
        if let Some(result) = result {
            match result {
                TypeRef::String | TypeRef::Json => {
                    let mut all = args.clone();
                    all.extend([
                        "$text".to_owned(),
                        "$capacity".to_owned(),
                        "$length".to_owned(),
                        "rt.diagnostic".to_owned(),
                    ]);
                    let read =
                        format!("rt.readText(($text, $capacity, $length) => c.{}({}))", function.c, all.join(", "));
                    let value = if *result == TypeRef::Json { format!("convert.jsonDecode({read})") } else { read };
                    statements.push(format!("return {value};"));
                    return Ok(Self::encoding(&statements, call));
                }
                TypeRef::Optional(inner) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                    return Err("the Dart emitter returns no optional text yet".to_owned());
                }
                TypeRef::List(item) if function.result_len.is_some() => {
                    let input = names::member(function.result_len.as_deref().unwrap_or_default());
                    let c_item = self.c_value(item, Place::Field)?;
                    let native = self.native(&c_item)?;
                    statements
                        .push(format!("final $out = {input}.isEmpty ? ffi.nullptr : $e<{native}>({input}.length);"));
                    args.push("$out".to_owned());
                    let value = self.read(item, "$out[$i]", Objects::Lent)?;
                    ending = Some(format!("return [for (var $i = 0; $i < {input}.length; $i++) {value}];"));
                }
                TypeRef::List(item) => {
                    let TypeRef::Ref(id) = &**item else {
                        return Err(format!("the Dart emitter returns no list of {item:?}"));
                    };
                    let def = self.model.ty(id)?;
                    let view = def.c.list.as_deref().ok_or_else(|| format!("`{id}` has no C list view"))?;
                    statements.push(format!("final $out = $e<c.{view}>();"));
                    statements.push(format!("$out.ref.size = ffi.sizeOf<c.{view}>();"));
                    args.push("$out".to_owned());
                    let value = self.read(
                        item,
                        &format!("rt.itemAt<c.{}>($out.ref.items, $out.ref.item_size, $i).ref", def.c.name),
                        Objects::Lent,
                    )?;
                    ending = Some(format!("return [for (var $i = 0; $i < $out.ref.count; $i++) {value}];"));
                }
                result => {
                    let (value, optional) = match result {
                        TypeRef::Optional(inner) => (&**inner, true),
                        value => (value, false),
                    };
                    let c_type = match value {
                        TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                            CType::named(self.model.ty(id)?.c.name.clone())
                        }
                        value => self.c_value(value, Place::Field)?,
                    };
                    let native = self.native(&c_type)?;
                    statements.push(format!("final $out = $e<{native}>();"));
                    let is_struct = matches!(&c_type, CType::Named(named)
                        if matches!(self.types.named.get(named), Some(super::ffi::Named::Struct)));
                    if let (true, TypeRef::Ref(id)) = (is_struct, value) {
                        let sized = matches!(
                            self.model.ty(id)?.kind,
                            TypeKind::Record { sized: true, .. }
                                | TypeKind::Options { sized: true, .. }
                                | TypeKind::Union { sized: true, .. }
                        );
                        if sized {
                            statements.push(format!("$out.ref.size = ffi.sizeOf<{native}>();"));
                        }
                    }
                    args.push("$out".to_owned());
                    let raw = if is_struct { "$out.ref" } else { "$out.value" };
                    let decoded = if optional && c_abi::holds_none(self.model, value)? {
                        self.read(result, raw, Objects::Owned)?
                    } else {
                        self.read(value, raw, Objects::Owned)?
                    };
                    if optional && !c_abi::holds_none(self.model, value)? {
                        statements.push("final $has = $e<ffi.Bool>();".to_owned());
                        args.push("$has".to_owned());
                        ending = Some(format!("return $has.value ? {decoded} : null;"));
                    } else {
                        ending = Some(format!("return {decoded};"));
                    }
                }
            }
        }
        statements.push(format!("$e.check({});", Self::c_call(function, &args)));
        statements.extend(call.after.iter().cloned());
        if let Some(ending) = ending {
            statements.push(ending);
        }
        Ok(Self::encoding(&statements, call))
    }

    /// `rt.encoding(...)` of `statements`, which retires the call's
    /// consumed handles whatever it returns.
    fn encoding(statements: &[String], call: &Call) -> String {
        if call.consumed.is_empty() {
            return format!("rt.encoding(($e) {{\n{}    }})", self::statements(statements, 6));
        }
        let retire: Vec<String> = call.consumed.iter().map(|handle| format!("{handle};")).collect();
        format!(
            "rt.encoding(($e) {{\n      try {{\n{}      }} finally {{\n{}      }}\n    }})",
            self::statements(statements, 8),
            self::statements(&retire, 8)
        )
    }

    /// The closure that reads a completion's value of `ty` from its
    /// result.
    fn completion_decode(&self, ty: &TypeRef) -> Result<String, String> {
        if *ty == TypeRef::Bytes {
            return Ok("($result) => rt.bytesOf($result.value.cast(), $result.value_count)".to_owned());
        }
        let value = c_abi::completion_value(self.model, ty)?;
        let item_ty = match ty {
            TypeRef::Optional(inner) | TypeRef::List(inner) => &**inner,
            ty => ty,
        };
        let native = self.native(&value.item)?;
        let is_struct = matches!(&value.item, CType::Named(named)
            if matches!(self.types.named.get(named), Some(super::ffi::Named::Struct)));
        let raw =
            if is_struct { format!("$item.cast<{native}>().ref") } else { format!("$item.cast<{native}>().value") };
        let read = self.read(item_ty, &raw, Objects::Owned)?;
        let helper = match value.count {
            ValueCount::One => "one",
            ValueCount::Optional => "optional",
            ValueCount::List => "list",
        };
        let item = self.dart_type(item_ty)?;
        Ok(format!("($result) => rt.{helper}<{item}>($result, ($item) => {read})"))
    }

    /// The private trampoline of stream callback `def`, which delivers each
    /// call's item to the stream of the registration that it names.
    pub(super) fn trampoline(&self, def: &TypeDef) -> Result<String, String> {
        let TypeKind::Callback { params, stream: Some(stream), .. } = &def.kind else {
            return Err(format!("`{}` is no stream callback", def.id));
        };
        let members = c_abi::callback_params(self.model, params)?;
        let item_def = self.model.ty(&stream.item)?;
        let item = names::ty(&stream.item);
        let mut dart_params = Vec::new();
        for member in &members {
            dart_params.push(format!(
                "{} ${}",
                self.types.dart(&member.ty, "ffi.", "c.")?,
                names::member(&member.name)
            ));
        }
        // Each parameter's Dart value, by name.
        let mut values = Vec::new();
        // The objects that the call gives, which the trampoline owns before
        // it reads anything else, and the calls that release them when the
        // item reaches no consumer, so that their library gets its default
        // answer.
        let mut owned = Vec::new();
        let mut discards = Vec::new();
        for param in params {
            let raw = format!("${}", names::member(&param.name));
            let objects = if param.pass == Pass::Owned { Objects::Owned } else { Objects::Lent };
            if let (Pass::Owned, TypeRef::Ref(id)) = (param.pass, &param.ty)
                && !stream.batch
                && let object @ TypeDef { kind: TypeKind::Object { phases: Phases::One }, .. } = self.model.ty(id)?
                && object.c.release.is_some()
            {
                let local = names::member(&param.name);
                let release = if Self::scoped(object) { "close" } else { "release" };
                owned.push(format!("  final {local} = {}._({raw});", names::ty(id)));
                discards.push(format!("{local}.{release}"));
                values.push((param.name.as_str(), local));
                continue;
            }
            let value = match &param.ty {
                TypeRef::List(item_ty) => {
                    let view = match &**item_ty {
                        TypeRef::Ref(id) => {
                            self.model.ty(id)?.c.list.is_some().then(|| self.model.ty(id)).transpose()?
                        }
                        _ => None,
                    };
                    if let Some(item_def) = view {
                        let at =
                            format!("rt.itemAt<c.{}>({raw}.ref.items, {raw}.ref.item_size, $i).ref", item_def.c.name);
                        let read = self.read(item_ty, &at, Objects::Lent)?;
                        format!("[for (var $i = 0; $i < {raw}.ref.count; $i++) {read}]")
                    } else {
                        let count =
                            param.c_count.as_deref().ok_or_else(|| format!("`{}` has no C count", param.name))?;
                        let read = self.read(item_ty, &format!("{raw}[$i]"), Objects::Lent)?;
                        format!("[for (var $i = 0; $i < ${}; $i++) {read}]", names::member(count))
                    }
                }
                TypeRef::Bytes => {
                    let count = param.c_count.as_deref().ok_or_else(|| format!("`{}` has no C count", param.name))?;
                    format!("rt.bytesOf({raw}, ${})", names::member(count))
                }
                ty => {
                    let c_type = self.c_value(ty, Place::CallbackParam)?;
                    match (ty, &c_type) {
                        (TypeRef::Optional(inner), CType::Pointer { to, .. })
                            if !c_abi::holds_none(self.model, inner)? =>
                        {
                            let is_struct = matches!(&**to, CType::Named(named)
                                if matches!(self.types.named.get(named), Some(super::ffi::Named::Struct)));
                            let at = if is_struct { format!("{raw}.ref") } else { format!("{raw}.value") };
                            format!("{raw} == ffi.nullptr ? null : {}", self.read(inner, &at, objects)?)
                        }
                        (_, CType::Pointer { .. }) if !matches!(ty, TypeRef::NativePointer | TypeRef::Optional(_)) => {
                            self.read(ty, &format!("{raw}.ref"), objects)?
                        }
                        _ => self.read(ty, &raw, objects)?,
                    }
                }
            };
            values.push((param.name.as_str(), value));
        }
        let construct = if stream.batch {
            let [(_, list)] = values.as_slice() else {
                return Err(format!("`{}` delivers batches through one list parameter", def.id));
            };
            format!("rt.deliverAll<{item}>($userData, () => {list})")
        } else {
            let TypeKind::Record { fields, .. } = &item_def.kind else {
                return Err(format!("`{}`'s item `{}` is no record", def.id, item_def.id));
            };
            let mut args = Vec::new();
            for field in fields {
                let (_, value) = values
                    .iter()
                    .find(|(name, _)| *name == field.name)
                    .ok_or_else(|| format!("`{}` has no parameter for `{}.{}`", def.id, item_def.id, field.name))?;
                args.push(format!("{}: {value}", names::member(&field.name)));
            }
            let discard = match discards.as_slice() {
                [] => String::new(),
                [one] => format!(", discard: {one}"),
                many => format!(
                    ", discard: () {{ {}; }}",
                    many.iter().map(|call| format!("{call}()")).collect::<Vec<_>>().join("; ")
                ),
            };
            format!("rt.deliver<{item}>($userData, () => {item}({}){discard})", args.join(", "))
        };
        let callable = callable(def);
        let function = format!("_on{}", names::pascal(&def.id));
        let body = if owned.is_empty() {
            format!(" =>\n    {construct};\n")
        } else {
            format!(" {{\n{}\n  {construct};\n}}\n", owned.join("\n"))
        };
        Ok(format!(
            "final ffi.NativeCallable<c.{0}Function> {callable} =\n    ffi.NativeCallable<c.{0}Function>.isolateLocal(\n      \
             {function},\n    )..keepIsolateAlive = false;\n\nvoid {function}({1}){body}",
            def.c.name,
            dart_params.join(", "),
        ))
    }
}

/// The private `NativeCallable` of stream callback `def`.
fn callable(def: &TypeDef) -> String {
    format!("_{}Callable", names::member(&def.id))
}

/// `lines`, each indented by `indent` spaces and ended.
fn statements(lines: &[String], indent: usize) -> String {
    let pad = " ".repeat(indent);
    let mut out = String::new();
    for statement in lines {
        for line in statement.lines() {
            let _ = writeln!(out, "{pad}{line}");
        }
    }
    out
}

/// `text` with its first letter in lower case, to follow a colon.
fn lower_first(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) if chars.clone().next().is_some_and(char::is_lowercase) => {
            first.to_lowercase().chain(chars).collect()
        }
        _ => text.to_owned(),
    }
}
