//! The Go wrappers of the model's functions: methods of objects,
//! constructors and free functions.

use std::fmt::Write as _;

use mln_ffi_model::schema::{
    ErrorDoc, ErrorKind, Execution, Function, Overflow, Param, Pass, Phases, Role, Stream, TypeDef, TypeKind, TypeRef,
};

use super::code::Body;
use super::convert::{CValue, ctype};
use super::docs::Extra;
use super::{Emitter, Item, names};
use crate::emit::c_abi::{self, CType, Place};
use crate::emit::text::{join_and, words};

/// A registration of a stream callback that a function takes.
struct StreamParam<'a> {
    param: &'a Param,
    registration: &'a TypeDef,
    callback: &'a TypeDef,
    stream: &'a Stream,
    revoke: Option<&'a Function>,
}

impl Emitter<'_, '_> {
    /// Whether a value of `ty` holds user data that a call gives the
    /// library: a wake or a registration.
    fn gives_user_data(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::Wake => true,
            TypeRef::Optional(inner) | TypeRef::List(inner) => self.gives_user_data(inner),
            TypeRef::Ref(id) => match self.model.ty(id).map(|def| &def.kind) {
                Ok(TypeKind::Registration { .. }) => true,
                Ok(TypeKind::Options { fields, .. } | TypeKind::Record { fields, .. }) => {
                    fields.iter().any(|field| self.gives_user_data(&field.ty))
                }
                _ => false,
            },
            _ => false,
        }
    }

    /// The registration of a stream callback that `function` takes, if it
    /// takes one.
    fn stream_param<'f>(&'f self, function: &'f Function) -> Result<Option<StreamParam<'f>>, String> {
        let mut found = None;
        for param in &function.params {
            let TypeRef::Ref(id) = &param.ty else { continue };
            let registration = self.model.ty(id)?;
            let TypeKind::Registration { callback, revoke, .. } = &registration.kind else { continue };
            let callback = self.model.ty(callback)?;
            let TypeKind::Callback { stream: Some(stream), .. } = &callback.kind else { continue };
            if found.is_some() {
                return Err("the Go emitter returns no two streams of one call".to_owned());
            }
            let revoke = match revoke {
                Some(revoke) => Some(
                    self.api()
                        .functions
                        .iter()
                        .find(|function| &function.id == revoke)
                        .ok_or_else(|| format!("`{}`'s revoke `{revoke}` is no function", registration.id))?,
                ),
                None => None,
            };
            found = Some(StreamParam { param, registration, callback, stream, revoke });
        }
        Ok(found)
    }

    /// The wrapper of `function`.
    pub(crate) fn function(&self, function: &Function, _owner: Option<&TypeDef>) -> Result<Item, String> {
        let signature = c_abi::signature(self.model, function)?;
        let name = self.function_name(function);
        let receiver_def = match (&function.owner, function.role) {
            (Some(owner), role) if role != Role::Constructor => Some(self.model.ty(owner)?),
            _ => None,
        };
        let receiver = receiver_def.map(|def| names::receiver(&def.id));
        let head = match receiver_def {
            Some(def) => format!("func ({} *{}) {name}", names::receiver(&def.id), names::pascal(&def.id)),
            None => format!("func {name}"),
        };
        let extra_base = Extra { platforms: function.platforms.as_deref(), function: true, ..Extra::default() };
        if let (c_abi::Returns::Value(_), Some(result)) = (&signature.returns, &function.result) {
            let returns = self.go_type(result)?;
            let conv = self.decode(result, &CValue::value(format!("C.{}()", function.c)), true)?;
            if conv.fails {
                return Err("the Go emitter decodes no union that a C function returns itself".to_owned());
            }
            let mut source = self.doc(&name, &function.doc, &extra_base, 0);
            let _ = write!(source, "{head}() {returns} {{\n\treturn {}\n}}\n", conv.expr);
            return Ok(Item { source, dump: vec![format!("{head}() {returns}")] });
        }
        if let Some(receiver) = &receiver {
            for param in &function.params {
                if names::param(&param.name) == *receiver {
                    return Err(format!("the parameter `{}` takes the receiver's name", param.name));
                }
            }
        }
        for param in &function.params {
            let name = names::param(&param.name);
            if matches!(
                name.as_str(),
                "a" | "ctx"
                    | "err"
                    | "done"
                    | "completion"
                    | "stream"
                    | "sink"
                    | "out"
                    | "has"
                    | "handle"
                    | "diagnostic"
            ) || name.starts_with('c') && name.chars().nth(1).is_some_and(|c| c.is_ascii_uppercase())
            {
                return Err(format!("the parameter `{}` takes a name that the wrapper declares", param.name));
            }
        }
        let stream = self.stream_param(function)?;
        let completion = match &function.result {
            Some(TypeRef::Completion(value)) if function.role != Role::Dispose => Some(value.as_deref()),
            _ => None,
        };
        if stream.is_some() && !matches!(completion, None | Some(None)) {
            return Err("the Go emitter returns no stream with a completion's value".to_owned());
        }
        // An object result other than a constructor's is a new handle,
        // which the library can fail to make.
        let result_object = match &function.result {
            Some(TypeRef::Optional(inner)) => Some(&**inner),
            result => result.as_ref(),
        };
        let new_object = function.role != Role::Constructor && result_object.is_some_and(|ty| self.is_object(ty));
        let decode_fails = match &function.result {
            Some(TypeRef::Completion(_) | TypeRef::Started(_)) | None => false,
            Some(result) => self.decode_fails(result),
        };
        let encode_fails = function.params.iter().any(|param| self.encode_fails(&param.ty));
        let fallible = function.fallible
            || new_object
            || decode_fails
            || encode_fails
            || stream.is_some()
            || completion.is_some()
            || matches!(function.result, Some(TypeRef::Started(_)));
        let blocking = completion.is_some();
        // The Go results, and the values that an early return gives.
        let value_type = match (&stream, &function.result, completion) {
            (Some(stream), _, _) => {
                Some((format!("*Stream[{}]", names::pascal(&stream.stream.item)), "nil".to_owned()))
            }
            (None, _, Some(Some(value))) => Some((self.go_type(value)?, self.zero(value)?)),
            (None, _, Some(None)) | (None, None | Some(TypeRef::Completion(None)), None) => None,
            (None, Some(result), None) => Some((self.go_type(result)?, self.zero(result)?)),
        };
        let results = match (&value_type, fallible) {
            (Some((ty, _)), true) => format!(" ({ty}, error)"),
            (Some((ty, _)), false) => format!(" {ty}"),
            (None, true) => " error".to_owned(),
            (None, false) => String::new(),
        };
        let fail = match &value_type {
            Some((_, zero)) => format!("return {zero}, err"),
            None => "return err".to_owned(),
        };
        let mut params = Vec::new();
        if blocking {
            params.push("ctx context.Context".to_owned());
        }
        let mut body = Body::new(1);
        let mut args = Vec::new();
        let mut keep_alive = Vec::new();
        let mut consumed = Vec::new();
        let mut gives = completion.is_some() || matches!(function.result, Some(TypeRef::Started(_)));
        if let Some(receiver) = &receiver {
            args.push(format!("{receiver}.handle"));
            keep_alive.push(receiver.clone());
        }
        if let (Some(receiver), true) = (&receiver, c_abi::lent_result(self.model, function)) {
            body.line(format!("{receiver}.mu.Lock()"));
            body.line(format!("defer {receiver}.mu.Unlock()"));
        }
        if blocking {
            body.open("if err := ctx.Err(); err != nil {");
            body.line(&fail);
            body.end();
        }
        let mut conversions = Body::new(1);
        if let Some(stream) = &stream {
            gives = true;
            let item = names::pascal(&stream.stream.item);
            let overflow = match stream.stream.overflow {
                Overflow::DropOldest => "dropOldest",
                Overflow::DropNewest => "dropNewest",
                Overflow::Fail => "failOnOverflow",
            };
            let discard = self.discard(stream);
            conversions
                .line(format!("stream, sink := newStream[{item}]({}, {overflow}, {discard})", stream.stream.capacity));
        }
        for param in &function.params {
            let ident = names::param(&param.name);
            let local = format!("c{}", names::pascal(&param.name));
            if let Some(stream_param) = &stream
                && std::ptr::eq(stream_param.param, param)
            {
                let TypeKind::Registration { fields, .. } = &stream_param.registration.kind else { continue };
                let value = if fields.is_empty() {
                    format!("{}{{}}", names::pascal(&stream_param.registration.id))
                } else {
                    params.push(format!("{ident} {}", names::pascal(&stream_param.registration.id)));
                    ident.clone()
                };
                conversions.line(format!("{local}, err := {value}.toC(a, a.give(newUserData(sink)))"));
                conversions.open("if err != nil {");
                conversions.line(&fail);
                conversions.end();
                args.push(format!("cValue(a, {local})"));
                continue;
            }
            params.push(format!("{ident} {}", self.go_type(&param.ty)?));
            if self.gives_user_data(&param.ty) {
                gives = true;
            }
            if self.is_object(&param.ty) || matches!(&param.ty, TypeRef::Optional(inner) if self.is_object(inner)) {
                keep_alive.push(ident.clone());
                if param.pass == Pass::Consumed {
                    consumed.push(ident.clone());
                }
            }
            match &param.ty {
                TypeRef::List(item) => {
                    let count = format!("{local}Count");
                    if self.numeric(item) {
                        let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                        conversions.line(format!("{local}, {count} := cNumbers[{c_item}](a, {ident})"));
                    } else {
                        let conv = self.item_to_c(item)?;
                        if conv.fails {
                            conversions.line(format!("{local}, {count}, err := cListErr(a, {ident}, {})", conv.expr));
                            conversions.open("if err != nil {");
                            conversions.line(&fail);
                            conversions.end();
                        } else {
                            conversions.line(format!("{local}, {count} := cList(a, {ident}, {})", conv.expr));
                        }
                    }
                    args.push(local);
                    args.push(count);
                }
                TypeRef::Bytes => {
                    let count = format!("{local}Count");
                    conversions.line(format!("{local}, {count} := a.bytes({ident})"));
                    args.push(local);
                    args.push(count);
                }
                TypeRef::Optional(inner)
                    if !c_abi::holds_none(self.model, inner)?
                        && matches!(c_abi::value(self.model, &param.ty, Place::Param)?, CType::Pointer { .. }) =>
                {
                    let c_type = ctype(&c_abi::value(self.model, inner, Place::Field)?);
                    let value = if self.none_in_value(inner) { ident.clone() } else { format!("*{ident}") };
                    let conv = self.encode(inner, &value)?;
                    conversions.line(format!("var {local} *{c_type}"));
                    conversions.open(format!("if {ident} != nil {{"));
                    if conv.fails {
                        conversions.line(format!("value, err := {}", conv.expr));
                        conversions.open("if err != nil {");
                        conversions.line(&fail);
                        conversions.end();
                        conversions.line(format!("{local} = cValue(a, value)"));
                    } else {
                        conversions.line(format!("{local} = cValue(a, {})", conv.expr));
                    }
                    conversions.end();
                    args.push(local);
                }
                ty => {
                    let conv = self.encode(ty, &ident)?;
                    let pointer = matches!(c_abi::value(self.model, ty, Place::Param)?, CType::Pointer { .. })
                        && !matches!(ty, TypeRef::NativePointer)
                        && !matches!(ty, TypeRef::Optional(inner) if c_abi::holds_none(self.model, inner).unwrap_or(false));
                    if conv.fails {
                        conversions.line(format!("{local}, err := {}", conv.expr));
                        conversions.open("if err != nil {");
                        conversions.line(&fail);
                        conversions.end();
                        args.push(if pointer { format!("cValue(a, {local})") } else { local });
                    } else if pointer {
                        args.push(format!("cValue(a, {})", conv.expr));
                    } else {
                        args.push(conv.expr);
                    }
                }
            }
        }
        let declared_err = conversions.text().contains("err :=");
        // The completion, and where C writes the result.
        let mut ending = Body::new(1);
        let mut text = false;
        let mut notes = Vec::new();
        match (&function.result, completion) {
            (_, Some(value)) => {
                let decode = match value {
                    None => "noValue".to_owned(),
                    Some(value) => self.completion_decoder(value)?,
                };
                conversions.line(format!("done, completion := newCompletion(a, {decode})"));
                args.push("completion".to_owned());
            }
            (Some(TypeRef::Started(object)), None) => {
                let c_type = ctype(&c_abi::value(self.model, object, Place::Field)?);
                conversions.line("done, completion := newCompletion(a, noValue)");
                conversions.line(format!("var out {c_type}"));
                args.push("&out".to_owned());
                args.push("completion".to_owned());
                let TypeRef::Ref(id) = &**object else { return Err("a started value that is no object".to_owned()) };
                let object_type = names::pascal(id);
                ending.line(format!(
                    "return &Started[*{object_type}]{{object: new{object_type}(out), ready: done}}, nil"
                ));
                notes.push(format!(
                    "It returns the {} at once, which is the caller's whether or not it becomes ready: [Started.Wait] waits until it is.",
                    words(id)
                ));
            }
            (Some(TypeRef::List(item)), None) if function.result_len.is_some() => {
                let input = names::param(function.result_len.as_deref().unwrap_or_default());
                let c_item = ctype(&c_abi::value(self.model, item, Place::Field)?);
                conversions.line(format!("out := cArray[{c_item}](a, len({input}))"));
                args.push("first(out)".to_owned());
                if self.numeric(item) {
                    ending.line(format!("return goNumbers[{}](out), nil", self.go_type(item)?));
                } else {
                    let conv = self.item_from_c(item)?;
                    if conv.fails {
                        ending.line(format!("return goListOfErr(out, {})", conv.expr));
                    } else {
                        ending.line(format!("return goListOf(out, {}), nil", conv.expr));
                    }
                }
            }
            (Some(TypeRef::List(item)), None) => {
                let TypeRef::Ref(id) = &**item else {
                    return Err(format!("the Go emitter returns no list of {item:?}"));
                };
                let view = self.model.ty(id)?.c.list.clone().ok_or_else(|| format!("`{id}` has no C list view"))?;
                conversions.line(format!("var out C.{view}"));
                conversions.line("out.size = C.uint32_t(unsafe.Sizeof(out))");
                args.push("&out".to_owned());
                let conv = self.item_from_c(item)?;
                let helper = if conv.fails { "goListErr" } else { "goList" };
                let expr =
                    format!("{helper}(unsafe.Pointer(out.items), out.count, uintptr(out.item_size), {})", conv.expr);
                if conv.fails || fallible {
                    ending.line(if conv.fails { format!("return {expr}") } else { format!("return {expr}, nil") });
                } else {
                    ending.line(format!("return {expr}"));
                }
            }
            (Some(TypeRef::String | TypeRef::Json), None) => {
                if !fallible {
                    return Err("the Go emitter returns no text of an infallible function yet".to_owned());
                }
                text = true;
            }
            (Some(TypeRef::Optional(inner)), None) if matches!(**inner, TypeRef::String | TypeRef::Json) => {
                return Err("the Go emitter returns no optional text yet".to_owned());
            }
            (Some(result @ (TypeRef::Prim(_) | TypeRef::Ref(_) | TypeRef::Optional(_))), None) => {
                let (value, optional) = match result {
                    TypeRef::Optional(inner) => (&**inner, true),
                    value => (value, false),
                };
                let c_type = match value {
                    TypeRef::Ref(id) if matches!(self.model.ty(id)?.kind, TypeKind::Options { .. }) => {
                        format!("C.{}", self.model.ty(id)?.c.name)
                    }
                    value => ctype(&c_abi::value(self.model, value, Place::Field)?),
                };
                conversions.line(format!("var out {c_type}"));
                if matches!(
                    self.kind(value),
                    Some(
                        TypeKind::Record { sized: true, .. }
                            | TypeKind::Options { sized: true, .. }
                            | TypeKind::Union { sized: true, .. }
                    )
                ) {
                    conversions.line("out.size = C.uint32_t(unsafe.Sizeof(out))");
                }
                args.push("&out".to_owned());
                let has = optional && !c_abi::holds_none(self.model, value)?;
                if has {
                    conversions.line("var has C.bool");
                    args.push("&has".to_owned());
                    ending.open("if !has {");
                    ending.line(if fallible { "return nil, nil" } else { "return nil" });
                    ending.end();
                }
                if optional && self.is_object(value) {
                    ending.open("if out == 0 {");
                    ending.line(if fallible { "return nil, nil" } else { "return nil" });
                    ending.end();
                }
                let conv = self.decode(value, &CValue::value("out"), true)?;
                let pointer = optional && !self.none_in_value(value);
                match (conv.fails, pointer) {
                    (true, false) => ending.line(format!("return {}", conv.expr)),
                    (true, true) => {
                        ending.line(format!("value, err := {}", conv.expr));
                        ending.line("return &value, err");
                    }
                    (false, false) => {
                        ending.line(if fallible {
                            format!("return {}, nil", conv.expr)
                        } else {
                            format!("return {}", conv.expr)
                        });
                    }
                    (false, true) => {
                        ending.line(if fallible {
                            format!("return new({}), nil", conv.expr)
                        } else {
                            format!("return new({})", conv.expr)
                        });
                    }
                }
            }
            (Some(TypeRef::Completion(None)) | None, None) => {}
            (Some(other), None) => return Err(format!("the Go emitter returns no {other:?}")),
        }
        let uses_arena = |text: &str| text.contains("(a,") || text.contains("(a)") || arena_used(text);
        let args_text = args.join(", ");
        let call_args = if text {
            args_text.clone()
        } else if args_text.is_empty() {
            "diagnostic".to_owned()
        } else {
            format!("{args_text}, diagnostic")
        };
        let c_call = format!("C.{}({call_args})", function.c);
        let expected = signature.params.len() - 1 - usize::from(text) * 3;
        if args.len() != expected {
            return Err(format!("the Go emitter passes {} arguments where C takes {expected}", args.len()));
        }
        let mut call = Body::new(1);
        let assign = if declared_err { "err =" } else { "err :=" };
        if text {
            let text_args = if args_text.is_empty() {
                "text, capacity, length, diagnostic".to_owned()
            } else {
                format!("{args_text}, text, capacity, length, diagnostic")
            };
            call.open("value, err := readText(func(text *C.char, capacity C.size_t, length *C.size_t, diagnostic *C.mln_diagnostic) C.mln_status {");
            call.line(format!("return C.{}({text_args})", function.c));
            call.close("})");
        } else if fallible {
            call.open(format!("{assign} call(func(diagnostic *C.mln_diagnostic) C.mln_status {{"));
            call.line(format!("return {c_call}"));
            call.close("})");
        } else {
            call.open(format!("mustCall(\"{}\", func(diagnostic *C.mln_diagnostic) C.mln_status {{", function.c));
            call.line(format!("return {c_call}"));
            call.close("})");
        }
        for value in &keep_alive {
            call.line(format!("runtime.KeepAlive({value})"));
        }
        for value in &consumed {
            call.line(format!("{value}.retire()"));
        }
        if function.consumes
            && let Some(receiver) = &receiver
        {
            call.line(format!("{receiver}.retire()"));
        }
        if fallible {
            call.open("if err != nil {");
            call.line(&fail);
            call.end();
        }
        if gives {
            call.line("a.keep()");
        }
        if let Some(receiver) = &receiver
            && (function.retires || matches!(function.role, Role::Release | Role::Dispose))
        {
            call.line(format!("{receiver}.retire()"));
        }
        if let Some(stream) = &stream {
            if let Some(revoke) = stream.revoke {
                let revoke_signature = c_abi::signature(self.model, revoke)?;
                let mut revoke_args = Vec::new();
                for member in &revoke_signature.params {
                    revoke_args.push(match member.name.as_str() {
                        "completion" | "out_diagnostic" => "nil".to_owned(),
                        _ if revoke.owner.is_some() && revoke_args.is_empty() => "handle".to_owned(),
                        other => return Err(format!("the revoke `{}` takes `{other}`", revoke.id)),
                    });
                }
                if revoke.owner.is_some() {
                    let receiver = receiver
                        .as_deref()
                        .ok_or_else(|| format!("`{}` revokes with a method but isn't one", function.id))?;
                    call.line(format!("handle := {receiver}.handle"));
                }
                call.line(format!("stream.setRevoke(func() {{ C.{}({}) }})", revoke.c, revoke_args.join(", ")));
            }
            if completion.is_some() {
                call.open("if _, err := done.wait(ctx); err != nil {");
                call.line("stream.cancel(err)");
                call.line("return nil, err");
                call.end();
            }
            call.line("return stream, nil");
        } else if let Some(value) = completion {
            if value.is_some() {
                call.line("return done.wait(ctx)");
            } else {
                call.line("_, err = done.wait(ctx)");
                call.line("return err");
            }
        } else if text {
            let value = if matches!(function.result, Some(TypeRef::Json)) { "json.RawMessage(value)" } else { "value" };
            call.line(format!("return {value}, err"));
        } else if !ending.is_empty() {
            call.extend(ending);
        } else if fallible {
            call.line("return nil");
        }
        let mut statements = Body::new(1);
        let conversions_text = conversions.text();
        let call_text = call.text();
        if uses_arena(&conversions_text) || uses_arena(&call_text) {
            statements.line("a := new(arena)");
            statements.line("defer a.free()");
        }
        let mut whole = body;
        whole.extend(statements);
        whole.extend(conversions);
        whole.extend(call);
        let mut text_body = whole.text();
        // The call's `err` is new unless a conversion declared it.
        if !text_body.contains("err :=") && text_body.contains("\terr = call(") {
            text_body = text_body.replacen("\terr = call(", "\terr := call(", 1);
        }
        if text_body.contains("_, err = done.wait") && !text_body.contains("err :=") && !text_body.contains("var err") {
            text_body = text_body.replacen("_, err = done.wait", "_, err := done.wait", 1);
        }
        // Notes.
        let mut retired: Vec<String> = Vec::new();
        if function.consumes {
            retired.push(receiver.clone().unwrap_or_default());
        }
        retired.extend(
            function.params.iter().filter(|param| param.pass == Pass::Consumed).map(|param| names::param(&param.name)),
        );
        if !retired.is_empty() {
            notes.push(format!(
                "The call takes {}, which no other call takes after it, whatever it returns.",
                join_and(&retired)
            ));
        }
        if function.retires {
            notes.push(format!(
                "Once it succeeds, the call ends {}, which no other call takes after it; after a failure, it can call again.",
                receiver.unwrap_or_default()
            ));
        }
        if let Some(value) = completion {
            let _ = value;
            notes.push(
                "It blocks until the work completes, or until ctx is done, which leaves the work to go on.".to_owned(),
            );
            if function.execution == Execution::Command {
                notes.push("The call sends the command before it blocks: commands apply in the order that their calls send them.".to_owned());
            }
        }
        if let Some(stream) = &stream {
            notes.push(self.stream_note(stream, function));
        }
        if new_object && let Some(TypeRef::Ref(id)) = result_object {
            notes.push(match self.phases(&TypeRef::Ref(id.clone())) {
                Some(Phases::Two) => "The result is the caller's, which its Release or Dispose tears down.".to_owned(),
                _ => format!(
                    "The result is the caller's, which {} once it's unreachable.",
                    if self.model.ty(id)?.c.release.is_some() {
                        "its Close releases, or the binding"
                    } else {
                        "the binding releases"
                    }
                ),
            });
        }
        if function.thread_bound {
            let owner = receiver_def.map_or_else(String::new, |def| words(&def.id));
            notes.push(format!(
                "The {owner} belongs to the first thread that calls one of its thread-bound methods, until it's released, \
                 and a call from another thread fails with [ErrWrongThread]: a goroutine that makes these calls locks \
                 itself to its thread with [runtime.LockOSThread] first."
            ));
        }
        if function.after_release {
            notes.push("It takes its object while a release or dispose of it is pending, until the teardown that started ends.".to_owned());
        }
        if function.role == Role::Dispose && function.result.is_some() {
            notes
                .push("A dispose while a release or dispose is pending leaves the object to that teardown.".to_owned());
        }
        let mut errors: Vec<ErrorDoc> = function.errors.clone();
        if decode_fails {
            errors.push(ErrorDoc {
                kind: ErrorKind::Failed,
                doc: "when the result holds a kind of union that this binding doesn't know, of a newer library's."
                    .to_owned(),
            });
        }
        let extra = Extra {
            errors: &errors,
            completion_errors: &function.completion_errors,
            notes,
            platforms: function.platforms.as_deref(),
            params: function.params.iter().map(|param| (param.name.clone(), names::param(&param.name))).collect(),
            function: true,
        };
        let mut source = self.doc(&name, &function.doc, &extra, 0);
        let signature_line = format!("{head}({}){results}", params.join(", "));
        let _ = write!(source, "{signature_line} {{\n{text_body}}}\n");
        Ok(Item { source, dump: vec![signature_line] })
    }

    /// The decoder of a completion's value of `value`: a function of a
    /// `*C.mln_completion_result`.
    fn completion_decoder(&self, value: &TypeRef) -> Result<String, String> {
        let c_value = c_abi::completion_value(self.model, value)?;
        let go = self.go_type(value)?;
        let item = match value {
            TypeRef::Optional(inner) | TypeRef::List(inner) => &**inner,
            TypeRef::Bytes => return Ok("completionBytes".to_owned()),
            value => value,
        };
        let conv = self.item_from_c(item)?;
        let convert = if conv.fails { conv.expr } else { format!("infallible({})", conv.expr) };
        let helper = match c_value.count {
            c_abi::ValueCount::One => "completionOne",
            c_abi::ValueCount::List => "completionList",
            c_abi::ValueCount::Optional if self.none_in_value(item) => "completionOrZero",
            c_abi::ValueCount::Optional => "completionOptional",
        };
        Ok(format!(
            "func(result *C.mln_completion_result) ({go}, error) {{\n\treturn {helper}(result, {})\n}}",
            convert.replace('\n', "\n\t")
        ))
    }

    /// The function that releases the objects of a stream's item that it
    /// drops, or `nil`.
    fn discard(&self, stream: &StreamParam<'_>) -> String {
        let TypeKind::Callback { params, .. } = &stream.callback.kind else { return "nil".to_owned() };
        if stream.stream.batch {
            return "nil".to_owned();
        }
        let owned: Vec<String> = params
            .iter()
            .filter(|param| param.pass == Pass::Owned && self.is_object(&param.ty))
            .filter(|param| matches!(self.kind(&param.ty), Some(TypeKind::Object { phases: Phases::One })))
            .map(|param| format!("item.{}.Close()", names::pascal(&param.name)))
            .collect();
        if owned.is_empty() {
            return "nil".to_owned();
        }
        format!("func(item {}) {{ {} }}", names::pascal(&stream.stream.item), owned.join("; "))
    }

    /// What a function's doc says of the stream that it returns.
    fn stream_note(&self, stream: &StreamParam<'_>, function: &Function) -> String {
        let capacity = stream.stream.capacity;
        let mut note = match stream.stream.overflow {
            Overflow::DropOldest => {
                format!("At most {capacity} items wait: a full stream drops the oldest, which [Stream.Dropped] counts.")
            }
            Overflow::DropNewest => {
                format!("At most {capacity} items wait: a full stream drops the newest, which [Stream.Dropped] counts.")
            }
            Overflow::Fail => format!(
                "At most {capacity} items wait: a stream that would hold more ends with [ErrStreamOverflow] after them."
            ),
        };
        match stream.revoke {
            Some(revoke) => {
                let _ = write!(
                    note,
                    " Closing the stream, or dropping it, ends it and calls [{}] unless the library ended it first.",
                    self.links.functions.get(&revoke.id).cloned().unwrap_or_default()
                );
            }
            None => note.push_str(" Closing the stream, or dropping it, ends it, and drops the items that come after."),
        }
        if function.execution == Execution::Command {
            note.push_str(" When the command fails, it returns the failure, and no stream.");
        }
        note
    }
}

/// Whether `text` uses the arena `a`: `a.` after a character that can't end
/// an identifier.
fn arena_used(text: &str) -> bool {
    text.match_indices("a.").any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.' || c == '"')
    })
}
