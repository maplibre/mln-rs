//! The lowering that every direct Rust adapter which hides the library's
//! threads shares, such as Python's and TypeScript's: how each function of
//! the surface is called, from the values that the host gives it, and what
//! it returns to the host, whatever the language's arguments look like.
//!
//! - An object's one constructor is its class's own, unless it returns a
//!   started object; several constructors are static functions.
//! - A registration's callback leaves the inputs. A stream callback's calls
//!   become the function's result, a stream of its item records, which a
//!   command that registers the callback ends with its failure, and a
//!   synchronous one gives way to its rules, an input of their own. The
//!   registration's other fields are inputs, as options' are.
//! - A function whose result is a completion completes later: a command is
//!   sent as it's called. A dispose's completion stays with the binding.
//! - A function that has no form yet is left out, with the reason, which
//!   the binding's API dump lists.
//!
//! Each language arranges the inputs as its arguments ([`Plan::lower`]'s
//! projection). [`Plan::decoded`] and [`Plan::encoded`] are the types that
//! values cross into Rust and out of it as, which the adapter converts.

use std::collections::BTreeSet;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::{Doc, Execution, Field, Function, Pass, Phases, Role, Stream, TypeDef, TypeKind, TypeRef};

/// The functions of the surface in a language's form `F`, and the types
/// that their values cross as.
pub(crate) struct Plan<'a, F> {
    pub(crate) index: &'a Index<'a>,
    pub(crate) functions: Vec<F>,
    /// The types whose values cross from the host into Rust.
    pub(crate) decoded: BTreeSet<&'a str>,
    /// The types whose values cross from Rust into the host.
    pub(crate) encoded: BTreeSet<&'a str>,
    /// The objects that a call consumes as an argument.
    pub(crate) consumed: BTreeSet<&'a str>,
    /// The functions left out, by id, with the reason.
    pub(crate) skipped: Vec<(&'a str, String)>,
    /// Whether a value that crosses into Rust, and one that crosses out of
    /// it, holds an error kind.
    pub(crate) error_kind: (bool, bool),
}

/// How the host calls a function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// The class's own constructor: its object's only one, which returns
    /// the object at once.
    Class,
    /// A static function of the class: one of several constructors, or one
    /// that returns a started object.
    Static,
    /// A method of an object.
    Method,
    /// A function of a module.
    Free,
}

/// What a call returns to the host.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Returns<'a> {
    Nothing,
    Value(&'a TypeRef),
    /// The completion's value, if it has one, once the work completes.
    Completion(Option<&'a TypeRef>),
    /// The object, once it's ready.
    Started(&'a TypeRef),
    /// A stream of a stream callback's items.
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

/// When a value may be left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Default {
    Required,
    /// None, for an optional value.
    None,
    /// Empty, for a list.
    Empty,
    /// The defaults of options.
    Defaults,
}

/// What a host's input is of the function's parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// A parameter of a value.
    Param,
    /// A field of an options or registration parameter.
    Field,
    /// The rules that a synchronous callback gives way to.
    Rules,
}

/// A value that the host gives a function.
pub(crate) struct Input<'a> {
    /// The model's name: a parameter's, a field's, or `rules`.
    pub(crate) name: &'a str,
    pub(crate) ty: TypeRef,
    pub(crate) pass: Pass,
    pub(crate) default: Default,
    pub(crate) source: Source,
    pub(crate) doc: Option<&'a Doc>,
}

/// How the adapter makes a parameter's value from the host's values, by
/// their slots `S`: an index of [`Lowered::inputs`], or of a language's
/// arguments.
pub(crate) enum ParamPlan<'a, S> {
    Value {
        arg: S,
    },
    Options {
        name: &'a str,
        def: &'a TypeDef,
        fields: Vec<(&'a Field, S)>,
    },
    Registration {
        name: &'a str,
        def: &'a TypeDef,
        callback: &'a TypeDef,
        delivery: Delivery<'a, S>,
        fields: Vec<(&'a Field, S)>,
    },
}

/// How a registration's callback reaches the library.
pub(crate) enum Delivery<'a, S> {
    /// Its calls queue for the function's result.
    Stream(&'a Stream),
    /// Its rules, from an input, decide in its place.
    Rules { def: &'a TypeDef, arg: S },
}

impl<'a, S> ParamPlan<'a, S> {
    /// The plan with each slot mapped by `slot`.
    pub(crate) fn map<T>(self, mut slot: impl FnMut(S) -> T) -> ParamPlan<'a, T> {
        let mut fields = |fields: Vec<(&'a Field, S)>| -> Vec<(&'a Field, T)> {
            fields.into_iter().map(|(field, arg)| (field, slot(arg))).collect()
        };
        match self {
            Self::Value { arg } => ParamPlan::Value { arg: slot(arg) },
            Self::Options { name, def, fields: inner } => ParamPlan::Options { name, def, fields: fields(inner) },
            Self::Registration { name, def, callback, delivery, fields: inner } => {
                let inner = fields(inner);
                let delivery = match delivery {
                    Delivery::Stream(stream) => Delivery::Stream(stream),
                    Delivery::Rules { def, arg } => Delivery::Rules { def, arg: slot(arg) },
                };
                ParamPlan::Registration { name, def, callback, delivery, fields: inner }
            }
        }
    }
}

/// A function as the host calls it, before a language arranges its inputs.
pub(crate) struct Lowered<'a> {
    pub(crate) model: &'a Function,
    pub(crate) shape: Shape,
    /// The values that the host gives, in the parameters' order.
    pub(crate) inputs: Vec<Input<'a>>,
    pub(crate) params: Vec<ParamPlan<'a, usize>>,
    pub(crate) returns: Returns<'a>,
}

/// What every language's form of a function has.
pub(crate) trait Projected<'a> {
    fn model(&self) -> &'a Function;
    fn params(&self) -> &[ParamPlan<'a, usize>];
}

impl<'a, F: Projected<'a>> Plan<'a, F> {
    /// The surface in a language's form: each function lowered, then
    /// projected by `project`, whose failure leaves the function out as
    /// the lowering's does. `emitter` names the language in the reasons.
    pub(crate) fn lower(
        index: &'a Index<'a>,
        emitter: &str,
        mut project: impl FnMut(Lowered<'a>) -> Result<F, String>,
    ) -> Self {
        let mut plan = Self {
            index,
            functions: Vec::new(),
            decoded: BTreeSet::new(),
            encoded: BTreeSet::new(),
            consumed: BTreeSet::new(),
            skipped: Vec::new(),
            error_kind: (false, false),
        };
        for function in &index.api.functions {
            // A function's types count only once the function is in.
            let saved = (plan.decoded.clone(), plan.encoded.clone(), plan.consumed.clone());
            match plan.function(function, emitter).and_then(&mut project) {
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
        plan
    }

    /// The free functions of `module`, or the functions of the object
    /// `owner` of `module`: those of its own module first, then those of
    /// impls in other modules, which its class gathers.
    pub(crate) fn functions_of(&self, owner: Option<&str>, module: &str) -> impl Iterator<Item = &F> {
        let ours = move |function: &&F| function.model().owner.as_deref() == owner;
        let own = self.functions.iter().filter(ours).filter(move |function| function.model().module == module);
        let extensions = self
            .functions
            .iter()
            .filter(ours)
            .filter(move |function| owner.is_some() && function.model().module != module);
        own.chain(extensions)
    }

    /// The language's form of `function`.
    pub(crate) fn function_of(&self, function: &Function) -> Option<&F> {
        self.functions.iter().find(|candidate| candidate.model().id == function.id)
    }

    /// The function whose parameter has the options or registration `id`.
    pub(crate) fn taker(&self, id: &str) -> Option<&F> {
        let mut takers = self.functions.iter().filter(|function| {
            function.params().iter().any(|param| match param {
                ParamPlan::Options { def, .. } => def.id == id,
                ParamPlan::Registration { def, callback, .. } => def.id == id || callback.id == id,
                ParamPlan::Value { .. } => false,
            })
        });
        let taker = takers.next();
        if takers.next().is_some() { None } else { taker }
    }
}

impl<'a, F> Plan<'a, F> {
    fn function(&mut self, function: &'a Function, emitter: &str) -> Result<Lowered<'a>, String> {
        let index = self.index;
        let fail = |what: &str| format!("`{}`: the {emitter} emitter generates no form for {what} yet", function.id);
        let shape = match (function.role, &function.owner) {
            (Role::Constructor, Some(owner)) => {
                let constructors = index
                    .api
                    .functions
                    .iter()
                    .filter(|other| other.owner.as_ref() == Some(owner) && other.role == Role::Constructor)
                    .count();
                // The class's own constructor can't await the object.
                let started = matches!(function.result, Some(TypeRef::Started(_)));
                if constructors == 1 && !started { Shape::Class } else { Shape::Static }
            }
            (Role::Free, _) => Shape::Free,
            _ => Shape::Method,
        };
        let mut inputs = Vec::new();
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
                            inputs.push(field_input(index, field));
                            (field, inputs.len() - 1)
                        })
                        .collect();
                    params.push(ParamPlan::Options { name: &param.name, def, fields });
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
                        self.encode(&TypeRef::Ref(callback_stream.item.clone()), emitter)?;
                        Delivery::Stream(callback_stream)
                    } else if let Some(rules) = rules {
                        let rules = index.ty(rules)?;
                        if !matches!(rules.kind, TypeKind::Record { .. }) {
                            return Err(fail("rules of an options type"));
                        }
                        inputs.push(Input {
                            name: "rules",
                            ty: TypeRef::Ref(rules.id.clone()),
                            pass: Pass::Owned,
                            default: Default::Required,
                            source: Source::Rules,
                            doc: Some(&rules.doc),
                        });
                        Delivery::Rules { def: rules, arg: inputs.len() - 1 }
                    } else {
                        return Err(fail("a callback that is neither a stream nor synchronous with rules"));
                    };
                    let fields = fields
                        .iter()
                        .map(|field| {
                            inputs.push(field_input(index, field));
                            (field, inputs.len() - 1)
                        })
                        .collect();
                    params.push(ParamPlan::Registration { name: &param.name, def, callback, delivery, fields });
                }
                Some((def, TypeKind::Callback { .. })) => return Err(fail(&format!("the bare callback `{}`", def.id))),
                _ => {
                    let default =
                        if matches!(param.ty, TypeRef::Optional(_)) { Default::None } else { Default::Required };
                    inputs.push(Input {
                        name: &param.name,
                        ty: param.ty.clone(),
                        pass: param.pass,
                        default,
                        source: Source::Param,
                        doc: None,
                    });
                    params.push(ParamPlan::Value { arg: inputs.len() - 1 });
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
        for input in &inputs {
            self.decode(&input.ty, emitter)?;
            // A consumed object, or an optional one.
            let object = match &input.ty {
                TypeRef::Optional(inner) => &**inner,
                ty => ty,
            };
            if input.pass == Pass::Consumed
                && let TypeRef::Ref(id) = object
            {
                self.consumed.insert(index.ty(id)?.id.as_str());
            }
        }
        match returns {
            Returns::Value(ty) | Returns::Completion(Some(ty)) | Returns::Started(ty) if shape != Shape::Class => {
                self.encode(ty, emitter)?;
            }
            _ => {}
        }
        Ok(Lowered { model: function, shape, inputs, params, returns })
    }

    /// Records that values of `ty` cross into Rust.
    fn decode(&mut self, ty: &TypeRef, emitter: &str) -> Result<(), String> {
        let mut found = BTreeSet::new();
        self.walk(ty, &mut found, emitter)?;
        self.decoded.extend(found);
        Ok(())
    }

    /// Records that values of `ty` cross out of Rust.
    fn encode(&mut self, ty: &TypeRef, emitter: &str) -> Result<(), String> {
        let mut found = BTreeSet::new();
        self.walk(ty, &mut found, emitter)?;
        // Options that Rust returns are a value of their own, which holds no
        // wake or registration of the host's to return.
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
    fn walk(&self, ty: &TypeRef, found: &mut BTreeSet<&'a str>, emitter: &str) -> Result<(), String> {
        match ty {
            TypeRef::List(item)
            | TypeRef::Optional(item)
            | TypeRef::Completion(Some(item))
            | TypeRef::Started(item) => self.walk(item, found, emitter),
            TypeRef::Ref(id) => {
                let def = self.index.ty(id)?;
                if !found.insert(def.id.as_str()) {
                    return Ok(());
                }
                match &def.kind {
                    TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } => {
                        for field in fields {
                            self.walk(&field.ty, found, emitter)?;
                        }
                        Ok(())
                    }
                    TypeKind::Union { variants, .. } => {
                        for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                            self.walk(payload, found, emitter)?;
                        }
                        Ok(())
                    }
                    TypeKind::Newtype { inner } => self.walk(inner, found, emitter),
                    // A flags value crosses as its bits, without its enum.
                    TypeKind::Flags { .. } | TypeKind::Object { .. } | TypeKind::Enum { .. } => Ok(()),
                    TypeKind::Registration { .. } | TypeKind::Callback { .. } => Err(format!(
                        "`{}`: the {emitter} emitter generates no form for a value of the {} kind yet",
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

/// Whether `def` is an object torn down in two phases.
pub(crate) fn two_phase(def: &TypeDef) -> bool {
    matches!(def.kind, TypeKind::Object { phases: Phases::Two })
}

/// Whether `def` is an object that a scope holds, such as a view that a
/// method begins: a single-phase object whose release ends the scope, which
/// `#[ffi::object(c_release = "..")]` names. The host closes it to end the
/// scope before the object is collected.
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

/// The input of an options or registration field.
fn field_input<'a>(index: &Index<'_>, field: &'a Field) -> Input<'a> {
    Input {
        name: &field.name,
        ty: field.ty.clone(),
        pass: Pass::Owned,
        default: field_default(index, field),
        source: Source::Field,
        doc: Some(&field.doc),
    }
}

/// When the field of options, a registration or a value of options may be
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

/// Whether `ty` is an options field that the adapter fills itself, which
/// the binding doesn't expose: an `Option<Registration>`, which it leaves
/// none, as the host's code can't run on a library thread while the
/// library waits for it, and a registration in options has no stream to
/// return.
pub(crate) fn supplied(index: &Index<'_>, ty: &TypeRef) -> bool {
    match ty {
        TypeRef::Optional(inner) => matches!(&**inner, TypeRef::Ref(id)
            if matches!(index.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. }))),
        _ => false,
    }
}
