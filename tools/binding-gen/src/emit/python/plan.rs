//! The binding surface in Python's shapes, which the Python modules and the
//! Rust adapter both follow.
//!
//! - An object is a class. Its one constructor is the class's call, and
//!   several constructors are static methods.
//! - A function's parameter of an options type becomes the options' fields,
//!   as keyword-only arguments: `T | None = None` for a field with a bit or a
//!   nullable type, an empty sequence for a list, required otherwise. An
//!   optional parameter is a keyword-only `T | None = None` too.
//! - A function that has no Python form yet is left out, and the package's
//!   `__init__` stub lists it with the reason.
//! - A registration's callback leaves the arguments. A stream callback's calls
//!   become the function's result, an async iterator of its stream's item
//!   records, which the function is named for, and which a command that
//!   registers the callback ends with its failure, and a synchronous one gives
//!   way to its rules, a positional argument. The registration's other fields
//!   are keyword-only arguments, as options' are.
//! - A function whose result is a completion is a coroutine of the
//!   completion's value, but a command, which the call sends at once and
//!   which returns an awaitable of its completion's value. A function that
//!   returns a started object is a coroutine of the object once it's ready,
//!   and a constructor that does is a static method, not the class's call.
//! - Options inside another value are a dataclass of keyword-only fields,
//!   each with the default that its argument would have.
//! - Records, which a stream's items are too, and union variants whose
//!   payload no other variant of the union carries are dataclasses. A
//!   variant of another payload is a dataclass of its own that holds it as
//!   `value`, and a variant without a payload one without fields.
//!
//! [`Plan::decoded`] and [`Plan::encoded`] are the types that values cross
//! into Rust and out of it as, which the adapter converts.

use std::collections::BTreeSet;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::{
    Doc, Execution, Field, Function, Pass, Phases, Role, Stream, TypeDef, TypeKind, TypeRef, Variant,
};

use super::names;

/// The Python form of the surface.
pub(crate) struct Plan<'a> {
    pub(crate) index: &'a Index<'a>,
    pub(crate) functions: Vec<PyFunction<'a>>,
    /// The types whose values cross from Python into Rust.
    pub(crate) decoded: BTreeSet<&'a str>,
    /// The types whose values cross from Rust into Python.
    pub(crate) encoded: BTreeSet<&'a str>,
    /// The objects that a call consumes as an argument.
    pub(crate) consumed: BTreeSet<&'a str>,
    /// The functions left out, by id, with the reason.
    pub(crate) skipped: Vec<(&'a str, String)>,
    /// Whether a value that crosses into Rust, and one that crosses out of
    /// it, holds an error kind.
    pub(crate) error_kind: (bool, bool),
}

/// How Python calls a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// The class's call: its object's only constructor.
    Class,
    /// A static method of the class: one of several constructors.
    Static,
    /// A method of an object.
    Method,
    /// A function of a module.
    Free,
}

/// What a call returns to Python.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Returns<'a> {
    Nothing,
    Value(&'a TypeRef),
    /// A coroutine of the completion's value, if it has one, or for a
    /// command, an awaitable of it.
    Completion(Option<&'a TypeRef>),
    /// A coroutine of the object, once it's ready.
    Started(&'a TypeRef),
    /// An async iterator of a stream callback's items.
    Stream {
        callback: &'a TypeDef,
        stream: &'a Stream,
        /// What revokes the registration once its consumer ends the
        /// stream.
        revoke: Option<&'a Function>,
        /// Whether the function is a command, which the call sends, and
        /// whose failure ends the stream with its error.
        command: bool,
    },
}

/// When an argument may be left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Default {
    Required,
    /// `None`, for an optional value.
    None,
    /// An empty sequence, for a list.
    Empty,
    /// `None`, for the defaults of options.
    Defaults,
}

/// A Python argument of a function.
pub(crate) struct Arg<'a> {
    pub(crate) name: String,
    pub(crate) ty: TypeRef,
    pub(crate) pass: Pass,
    pub(crate) keyword: bool,
    pub(crate) default: Default,
    pub(crate) doc: Option<&'a Doc>,
}

/// How the adapter makes a parameter's value from the arguments, by their
/// indices in [`PyFunction::args`].
pub(crate) enum ParamPlan<'a> {
    Value {
        arg: usize,
    },
    Options {
        name: &'a str,
        def: &'a TypeDef,
        fields: Vec<(&'a Field, usize)>,
    },
    Registration {
        name: &'a str,
        def: &'a TypeDef,
        callback: &'a TypeDef,
        delivery: Delivery<'a>,
        fields: Vec<(&'a Field, usize)>,
    },
}

/// How a registration's callback reaches the library.
pub(crate) enum Delivery<'a> {
    /// Its calls queue for the function's result.
    Stream(&'a Stream),
    /// Its rules, from an argument, decide in its place.
    Rules { def: &'a TypeDef, arg: usize },
}

/// A function as Python calls it.
pub(crate) struct PyFunction<'a> {
    pub(crate) model: &'a Function,
    pub(crate) name: String,
    pub(crate) shape: Shape,
    /// The positional arguments, then the keyword-only ones.
    pub(crate) args: Vec<Arg<'a>>,
    pub(crate) params: Vec<ParamPlan<'a>>,
    pub(crate) returns: Returns<'a>,
}

impl PyFunction<'_> {
    /// Whether the call is a coroutine. A function that returns a
    /// `Started` returns an awaitable `mln.Started` at once instead.
    pub(crate) fn is_async(&self) -> bool {
        self.completes() && !self.is_command()
    }

    /// Whether the call sends a command and returns an awaitable of its
    /// completion.
    pub(crate) fn is_command(&self) -> bool {
        self.completes() && self.model.execution == Execution::Command
    }

    fn completes(&self) -> bool {
        matches!(self.returns, Returns::Completion(_))
    }
}

/// A union variant's class: its payload's, or one of its own.
pub(crate) struct VariantClass<'a> {
    pub(crate) name: String,
    /// The payload record, when the record is the variant's class.
    pub(crate) record: Option<&'a TypeDef>,
}

impl<'a> Plan<'a> {
    pub(crate) fn new(index: &'a Index<'a>) -> Result<Self, String> {
        let mut plan = Self {
            index,
            functions: Vec::new(),
            decoded: BTreeSet::new(),
            encoded: BTreeSet::new(),
            consumed: BTreeSet::new(),
            skipped: Vec::new(),
            error_kind: (false, false),
        };
        for module in &index.api.modules {
            names::check_module(&module.name)?;
        }
        for function in &index.api.functions {
            // A function's types count only once the function is in.
            let saved = (plan.decoded.clone(), plan.encoded.clone(), plan.consumed.clone());
            match plan.function(function) {
                Ok(function) => plan.functions.push(function),
                Err(error) => {
                    (plan.decoded, plan.encoded, plan.consumed) = saved;
                    let error = error.strip_prefix(&format!("`{}`: ", function.id)).unwrap_or(&error).to_owned();
                    plan.skipped.push((&function.id, error));
                }
            }
        }
        let error_kind = |ids: &BTreeSet<&str>| {
            ids.iter().any(|id| {
                matches!(
                    index.ty(id).map(|def| &def.kind),
                    Ok(TypeKind::Record { fields, .. }) if fields.iter().any(|field| holds_error_kind(&field.ty))
                )
            })
        };
        plan.error_kind = (error_kind(&plan.decoded), error_kind(&plan.encoded));
        for def in &index.api.types {
            if let TypeKind::Union { variants, .. } = &def.kind {
                for variant in variants {
                    let class = plan.variant_class(def, variant)?;
                    if class.record.is_none() && index.ty(&names_id(&class.name)).is_ok() {
                        return Err(format!("`{}`'s variant class `{}` names another type", def.id, class.name));
                    }
                }
            }
        }
        Ok(plan)
    }

    /// The free functions of `module`, or the functions of the object
    /// `owner` of `module`: those of its own module first, then those of
    /// impls in other modules, which its class gathers.
    pub(crate) fn functions_of(&self, owner: Option<&str>, module: &str) -> impl Iterator<Item = &PyFunction<'a>> {
        let ours = move |function: &&PyFunction<'a>| function.model.owner.as_deref() == owner;
        let own = self.functions.iter().filter(ours).filter(move |function| function.model.module == module);
        let extensions = self
            .functions
            .iter()
            .filter(ours)
            .filter(move |function| owner.is_some() && function.model.module != module);
        own.chain(extensions)
    }

    /// The function that Python calls for `function`.
    pub(crate) fn function_of(&self, function: &Function) -> Option<&PyFunction<'a>> {
        self.functions.iter().find(|candidate| candidate.model.id == function.id)
    }

    /// The function whose parameter has the options or registration `id`.
    pub(crate) fn taker(&self, id: &str) -> Option<&PyFunction<'a>> {
        let mut takers = self.functions.iter().filter(|function| {
            function.params.iter().any(|param| match param {
                ParamPlan::Options { def, .. } => def.id == id,
                ParamPlan::Registration { def, callback, .. } => def.id == id || callback.id == id,
                ParamPlan::Value { .. } => false,
            })
        });
        let taker = takers.next();
        if takers.next().is_some() { None } else { taker }
    }

    /// The class of `union`'s `variant`.
    pub(crate) fn variant_class(&self, union: &'a TypeDef, variant: &Variant) -> Result<VariantClass<'a>, String> {
        let TypeKind::Union { variants, .. } = &union.kind else {
            return Err(format!("`{}` isn't a union", union.id));
        };
        if let Some(TypeRef::Ref(id)) = &variant.payload {
            let def = self.index.ty(id)?;
            let shared = variants.iter().filter(|other| other.payload == variant.payload).count() > 1;
            if matches!(def.kind, TypeKind::Record { .. }) && !shared {
                return Ok(VariantClass { name: names::pascal(&def.id), record: Some(def) });
            }
        }
        Ok(VariantClass { name: format!("{}{}", names::pascal(&variant.name), names::pascal(&union.id)), record: None })
    }

    fn function(&mut self, function: &'a Function) -> Result<PyFunction<'a>, String> {
        let index = self.index;
        let fail = |what: &str| format!("`{}`: the Python emitter generates no form for {what} yet", function.id);
        let shape = match (function.role, &function.owner) {
            (Role::Constructor, Some(owner)) => {
                let constructors = index
                    .api
                    .functions
                    .iter()
                    .filter(|other| other.owner.as_ref() == Some(owner) && other.role == Role::Constructor)
                    .count();
                // The class's call can't await the object.
                let started = matches!(function.result, Some(TypeRef::Started(_)));
                if constructors == 1 && !started { Shape::Class } else { Shape::Static }
            }
            (Role::Free, _) => Shape::Free,
            _ => Shape::Method,
        };
        let mut positional = Vec::new();
        let mut keyword = Vec::new();
        // Each parameter's plan, with its arguments' indices among their
        // kind, positional or keyword, until both lists are known.
        let mut params = Vec::new();
        let mut stream = None;
        for param in &function.params {
            let def = match &param.ty {
                TypeRef::Ref(id) => Some(index.ty(id)?),
                _ => None,
            };
            match def.map(|def| (def, &def.kind)) {
                Some((def, TypeKind::Options { fields, .. })) => {
                    let fields = fields
                        .iter()
                        .filter(|field| !supplied(index, &field.ty))
                        .map(|field| {
                            keyword.push(field_arg(index, field));
                            (field, Slot::Keyword(keyword.len() - 1))
                        })
                        .collect();
                    params.push(PendingParam::Options { name: &param.name, def, fields });
                }
                Some((def, TypeKind::Registration { callback, fields, .. })) => {
                    let callback = index.ty(callback)?;
                    let TypeKind::Callback { stream: callback_stream, rules, returns, .. } = &callback.kind else {
                        return Err(format!("`{}`'s callback `{}` isn't a callback", def.id, callback.id));
                    };
                    let delivery = if let Some(callback_stream) = callback_stream {
                        if stream.is_some() {
                            return Err(fail("two stream callbacks"));
                        }
                        if returns.is_some() {
                            return Err(fail("a stream callback with a result"));
                        }
                        let revoke = match &def.kind {
                            TypeKind::Registration { revoke: Some(revoke), .. } => {
                                let revoke =
                                    index.api.functions.iter().find(|function| &function.id == revoke).ok_or_else(
                                        || format!("`{}`'s `revoke` `{revoke}` isn't a function", def.id),
                                    )?;
                                if revoke.owner.is_some()
                                    && (revoke.owner != function.owner || function.role != Role::Method)
                                {
                                    return Err(fail("a revocation that is a method of another object"));
                                }
                                Some(revoke)
                            }
                            _ => None,
                        };
                        stream = Some((callback, callback_stream, revoke));
                        self.encode(&TypeRef::Ref(callback_stream.item.clone()))?;
                        PendingDelivery::Stream(callback_stream)
                    } else if let Some(rules) = rules {
                        let rules = index.ty(rules)?;
                        if !matches!(rules.kind, TypeKind::Record { .. }) {
                            return Err(fail("rules of an options type"));
                        }
                        positional.push(Arg {
                            name: "rules".to_owned(),
                            ty: TypeRef::Ref(rules.id.clone()),
                            pass: Pass::Owned,
                            keyword: false,
                            default: Default::Required,
                            doc: Some(&rules.doc),
                        });
                        PendingDelivery::Rules { def: rules, slot: Slot::Positional(positional.len() - 1) }
                    } else {
                        return Err(fail("a callback that is neither a stream nor synchronous with rules"));
                    };
                    let fields = fields
                        .iter()
                        .map(|field| {
                            keyword.push(field_arg(index, field));
                            (field, Slot::Keyword(keyword.len() - 1))
                        })
                        .collect();
                    params.push(PendingParam::Registration { name: &param.name, def, callback, delivery, fields });
                }
                Some((def, TypeKind::Callback { .. })) => return Err(fail(&format!("the bare callback `{}`", def.id))),
                _ if matches!(param.ty, TypeRef::Optional(_)) => {
                    keyword.push(Arg {
                        name: names::snake(&param.name),
                        ty: param.ty.clone(),
                        pass: param.pass,
                        keyword: true,
                        default: Default::None,
                        doc: None,
                    });
                    params.push(PendingParam::Value { slot: Slot::Keyword(keyword.len() - 1) });
                }
                _ => {
                    positional.push(Arg {
                        name: names::snake(&param.name),
                        ty: param.ty.clone(),
                        pass: param.pass,
                        keyword: false,
                        default: Default::Required,
                        doc: None,
                    });
                    params.push(PendingParam::Value { slot: Slot::Positional(positional.len() - 1) });
                }
            }
        }
        let returns = match (&function.result, stream) {
            (None, Some((callback, stream, revoke))) => Returns::Stream { callback, stream, revoke, command: false },
            (Some(TypeRef::Completion(None)), Some((callback, stream, revoke)))
                if function.execution == Execution::Command =>
            {
                Returns::Stream { callback, stream, revoke, command: true }
            }
            (Some(_), Some(_)) => return Err(fail("a stream callback with a result but a command's")),
            (None, None) => Returns::Nothing,
            // A dispose's completion stays with the binding.
            (Some(TypeRef::Completion(None)), None) if function.role == Role::Dispose => Returns::Nothing,
            (Some(TypeRef::Completion(value)), None) => Returns::Completion(value.as_deref()),
            (Some(TypeRef::Started(object)), None) => Returns::Started(object),
            (Some(result), None) => Returns::Value(result),
        };
        let offset = positional.len();
        let resolve = |slot: Slot| match slot {
            Slot::Positional(index) => index,
            Slot::Keyword(index) => offset + index,
        };
        let params = params
            .into_iter()
            .map(|param| match param {
                PendingParam::Value { slot } => ParamPlan::Value { arg: resolve(slot) },
                PendingParam::Options { name, def, fields } => ParamPlan::Options {
                    name,
                    def,
                    fields: fields.into_iter().map(|(field, slot)| (field, resolve(slot))).collect(),
                },
                PendingParam::Registration { name, def, callback, delivery, fields } => ParamPlan::Registration {
                    name,
                    def,
                    callback,
                    delivery: match delivery {
                        PendingDelivery::Stream(stream) => Delivery::Stream(stream),
                        PendingDelivery::Rules { def, slot } => Delivery::Rules { def, arg: resolve(slot) },
                    },
                    fields: fields.into_iter().map(|(field, slot)| (field, resolve(slot))).collect(),
                },
            })
            .collect();
        let mut args = positional;
        args.extend(keyword);
        let mut seen = BTreeSet::new();
        for arg in &args {
            if !seen.insert(arg.name.as_str()) {
                return Err(format!("`{}` takes two arguments named `{}` in Python", function.id, arg.name));
            }
            if ADAPTER_NAMES.contains(&arg.name.as_str()) || arg.name.starts_with("param_") {
                return Err(format!(
                    "`{}`: the Python binding declares `{}` itself, so no argument can take its name",
                    function.id, arg.name
                ));
            }
            self.decode(&arg.ty)?;
            // A consumed object, or an optional one.
            let object = match &arg.ty {
                TypeRef::Optional(inner) => &**inner,
                ty => ty,
            };
            if arg.pass == Pass::Consumed
                && let TypeRef::Ref(id) = object
            {
                self.consumed.insert(index.ty(id)?.id.as_str());
            }
        }
        match returns {
            Returns::Value(ty) | Returns::Completion(Some(ty)) | Returns::Started(ty) if shape != Shape::Class => {
                self.encode(ty)?;
            }
            _ => {}
        }
        let name = match (shape, &function.stream_name) {
            (Shape::Class, _) => "__init__".to_owned(),
            // A function that returns a stream is named for it.
            (_, Some(stream)) => names::snake(stream),
            (_, None) => names::snake(&function.name),
        };
        Ok(PyFunction { model: function, name, shape, args, params, returns })
    }

    /// Records that values of `ty` cross into Rust.
    fn decode(&mut self, ty: &TypeRef) -> Result<(), String> {
        let mut found = BTreeSet::new();
        self.walk(ty, &mut found)?;
        self.decoded.extend(found);
        Ok(())
    }

    /// Records that values of `ty` cross out of Rust.
    fn encode(&mut self, ty: &TypeRef) -> Result<(), String> {
        let mut found = BTreeSet::new();
        self.walk(ty, &mut found)?;
        // Options that Rust returns are a dataclass of their values, which
        // hold no wake or registration of the host's to return.
        for id in &found {
            let def = self.index.ty(id)?;
            if let TypeKind::Options { fields, .. } = &def.kind
                && let Some(field) = fields.iter().find(|field| self.takes_user_data(&field.ty))
            {
                return Err(format!("`{id}`: Rust returns no options that hold a host's `{}`", field.name));
            }
        }
        self.encoded.extend(found);
        Ok(())
    }

    /// Whether an options field of `ty` is a wake or a registration, which
    /// carries the host's code rather than a value.
    fn takes_user_data(&self, ty: &TypeRef) -> bool {
        let value = match ty {
            TypeRef::Optional(inner) => &**inner,
            ty => ty,
        };
        *value == TypeRef::Wake
            || matches!(value, TypeRef::Ref(id) if matches!(self.index.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. })))
    }

    /// Adds the types that a value of `ty` holds to `found`.
    fn walk(&self, ty: &TypeRef, found: &mut BTreeSet<&'a str>) -> Result<(), String> {
        match ty {
            TypeRef::List(item)
            | TypeRef::Optional(item)
            | TypeRef::Completion(Some(item))
            | TypeRef::Started(item) => self.walk(item, found),
            TypeRef::Ref(id) => {
                let def = self.index.ty(id)?;
                if !found.insert(def.id.as_str()) {
                    return Ok(());
                }
                match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        for field in fields {
                            self.walk(&field.ty, found)?;
                        }
                        Ok(())
                    }
                    TypeKind::Union { variants, .. } => {
                        for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                            self.walk(payload, found)?;
                        }
                        Ok(())
                    }
                    TypeKind::Newtype { inner } => self.walk(inner, found),
                    // A flags value crosses as its bits, without its enum.
                    TypeKind::Flags { .. } | TypeKind::Object { .. } | TypeKind::Enum { .. } => Ok(()),
                    TypeKind::Registration { .. } | TypeKind::Callback { .. } => Err(format!(
                        "`{}`: the Python emitter generates no form for a value of the {} kind yet",
                        def.id,
                        kind_name(&def.kind)
                    )),
                }
            }
            TypeRef::Prim(_)
            | TypeRef::String
            | TypeRef::Json
            | TypeRef::Bytes
            | TypeRef::NativePointer
            | TypeRef::NativeId(_)
            | TypeRef::WebObject
            | TypeRef::ErrorKind
            | TypeRef::Wake
            | TypeRef::Completion(None) => Ok(()),
        }
    }
}

/// Whether a value of `ty` is or holds an error kind.
fn holds_error_kind(ty: &TypeRef) -> bool {
    match ty {
        TypeRef::ErrorKind => true,
        TypeRef::Optional(inner) | TypeRef::List(inner) => holds_error_kind(inner),
        _ => false,
    }
}

/// The names that a method declares beside its arguments, in Python or in
/// the adapter's Rust, which also declares `param_<name>` for each options
/// or registration parameter.
const ADAPTER_NAMES: &[&str] =
    &["self", "slf", "py", "object", "started", "result", "created", "sender", "stream", "revoked", "value"];

/// Whether `def` is an object torn down in two phases.
pub(crate) fn two_phase(def: &TypeDef) -> bool {
    matches!(def.kind, TypeKind::Object { phases: Phases::Two })
}

/// Whether `def` is an object that a scope holds, such as a view that a
/// method begins: a single-phase object whose release ends the scope, which
/// `#[ffi::object(c_release = "..")]` names. Python closes it, or leaves its
/// `with` block, to end the scope before the object is collected.
pub(crate) fn scoped(def: &TypeDef) -> bool {
    matches!(def.kind, TypeKind::Object { phases: Phases::One })
        && def.c.release.as_ref().is_some_and(|release| *release != mln_ffi_model::c::release(&def.id))
}

/// The kind's name in messages.
pub(crate) fn kind_name(kind: &TypeKind) -> &'static str {
    match kind {
        TypeKind::Object { .. } => "object",
        TypeKind::Record { .. } => "record",
        TypeKind::Options { .. } => "options",
        TypeKind::Enum { .. } => "enum",
        TypeKind::Flags { .. } => "flags",
        TypeKind::Union { .. } => "union",
        TypeKind::Newtype { .. } => "newtype",
        TypeKind::Callback { .. } => "callback",
        TypeKind::Registration { .. } => "registration",
    }
}

/// The snake-case id that a class name would be the type of.
fn names_id(class: &str) -> String {
    mln_ffi_model::naming::snake(class)
}

/// The keyword-only argument of an options or registration field.
fn field_arg<'a>(index: &Index<'_>, field: &'a Field) -> Arg<'a> {
    Arg {
        name: names::snake(&field.name),
        ty: field.ty.clone(),
        pass: Pass::Owned,
        keyword: true,
        default: field_default(index, field),
        doc: Some(&field.doc),
    }
}

/// When the field of options, a registration or a class of options may be
/// left out.
pub(crate) fn field_default(index: &Index<'_>, field: &Field) -> Default {
    match &field.ty {
        // A wake is off for none.
        TypeRef::Optional(_) | TypeRef::Wake => Default::None,
        TypeRef::List(_) | TypeRef::Bytes => Default::Empty,
        TypeRef::Ref(id) if matches!(index.ty(id).map(|def| &def.kind), Ok(TypeKind::Options { .. })) => {
            Default::Defaults
        }
        _ => Default::Required,
    }
}

enum Slot {
    Positional(usize),
    Keyword(usize),
}

enum PendingParam<'a> {
    Value {
        slot: Slot,
    },
    Options {
        name: &'a str,
        def: &'a TypeDef,
        fields: Vec<(&'a Field, Slot)>,
    },
    Registration {
        name: &'a str,
        def: &'a TypeDef,
        callback: &'a TypeDef,
        delivery: PendingDelivery<'a>,
        fields: Vec<(&'a Field, Slot)>,
    },
}

enum PendingDelivery<'a> {
    Stream(&'a Stream),
    Rules { def: &'a TypeDef, slot: Slot },
}

/// Whether `ty` is an options field that the adapter fills itself, which
/// the binding doesn't expose: an `Option<Registration>`, which it leaves
/// none, as a Python callback can't run on a library thread while the
/// library waits for it, and a registration in options has no stream to
/// return.
pub(crate) fn supplied(index: &Index<'_>, ty: &TypeRef) -> bool {
    match ty {
        TypeRef::Optional(inner) => matches!(&**inner, TypeRef::Ref(id)
            if matches!(index.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. }))),
        _ => false,
    }
}
