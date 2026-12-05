//! The binding surface in `GObject`'s shapes, which the header and the Rust
//! adapter both follow.
//!
//! - An object is a final `GObject` class, and options a final class of one
//!   property for each field that a host gives.
//! - A record of plain values that never grows, such as a point, is a boxed
//!   struct with public fields; any other record is an opaque boxed type
//!   with a constructor of its fields and a getter for each.
//! - A union is an opaque boxed type with a constructor of each variant, its
//!   kind as an enum and a getter of each variant's payload.
//! - Enums are `GEnum`s and flags of 32 bits `GFlags`.
//! - A function whose result is a completion is an `_async` and `_finish`
//!   pair, as `GIO`'s are, and a function that takes a stream callback's
//!   registration returns a stream class of the callback's items in its
//!   place, which the function is named for.
//! - A function or type that has no `GObject` form yet is left out, and the
//!   header's API dump lists it with the reason.
//!
//! [`Plan::decoded`] and [`Plan::encoded`] are the records and unions whose
//! values cross into Rust and out of it, which the adapter converts.

use std::collections::BTreeSet;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::{
    Execution, Field, Function, Param, Pass, Phases, Prim, Repr, Role, Stream, TypeDef, TypeKind, TypeRef,
};

use super::names;

/// The `GObject` form of the surface.
pub(crate) struct Plan<'a> {
    pub(crate) index: &'a Index<'a>,
    /// The types that the binding declares, in the model's order.
    pub(crate) types: Vec<Type<'a>>,
    pub(crate) functions: Vec<GFunction<'a>>,
    /// The stream classes, by their items' record, in the order that the
    /// functions that return them come.
    pub(crate) streams: Vec<StreamClass<'a>>,
    /// The records and unions whose values cross from a host into Rust.
    pub(crate) decoded: BTreeSet<&'a str>,
    /// The records and unions whose values cross from Rust to a host.
    pub(crate) encoded: BTreeSet<&'a str>,
    /// The types and functions left out, by id, with the reason.
    pub(crate) skipped: Vec<(&'a str, String)>,
}

/// What a type of the surface is in `GObject`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shape {
    /// An object: a final class.
    Class,
    /// Options: a final class of properties.
    Options,
    /// A record of plain values that never grows: a boxed struct with
    /// public fields.
    Plain,
    /// Any other record: an opaque boxed type.
    Record,
    Enum,
    Flags,
    /// A union: an opaque boxed type, with its kind as an enum.
    Union,
}

/// A type that the binding declares.
#[derive(Clone, Copy)]
pub(crate) struct Type<'a> {
    pub(crate) def: &'a TypeDef,
    pub(crate) shape: Shape,
}

/// A stream class: the items of a stream callback's calls as signals.
pub(crate) struct StreamClass<'a> {
    /// The record of each item.
    pub(crate) item: &'a TypeDef,
}

/// What a call returns.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Returns<'a> {
    Nothing,
    Value(&'a TypeRef),
    /// An `_async` and `_finish` pair, whose `_finish` returns the
    /// completion's value, if it has one.
    Completion(Option<&'a TypeRef>),
    /// A stream class of a stream callback's items.
    Stream {
        stream: &'a Stream,
        /// What revokes the registration once its host ends the stream.
        revoke: Option<&'a Function>,
        /// Whether the function is a command, which the call sends, and
        /// whose failure closes the stream with its error.
        command: bool,
    },
}

/// How a parameter of the model crosses.
pub(crate) enum GParam<'a> {
    /// A value, as C's parameter of the same name.
    Value(&'a Param),
    /// Options, as a nullable instance of their class: none for the
    /// defaults.
    Options { param: &'a Param, def: &'a TypeDef },
    /// A stream callback's registration: its callback is the stream that
    /// the function returns, and its other fields C's parameters.
    Registration { param: &'a Param, def: &'a TypeDef, callback: &'a TypeDef, fields: &'a [Field] },
}

/// A function as `GObject` calls it.
pub(crate) struct GFunction<'a> {
    pub(crate) model: &'a Function,
    /// Its C symbol, without the `_async` and `_finish` of a completion.
    pub(crate) symbol: String,
    pub(crate) params: Vec<GParam<'a>>,
    pub(crate) returns: Returns<'a>,
    /// Whether it takes a `GError` location: everything but an infallible
    /// free function of plain values.
    pub(crate) throws: bool,
}

impl GFunction<'_> {
    /// Whether the call is an `_async` and `_finish` pair.
    pub(crate) fn is_async(&self) -> bool {
        matches!(self.returns, Returns::Completion(_))
    }

    /// Whether the call sends a command before it returns.
    pub(crate) fn is_command(&self) -> bool {
        self.model.execution == Execution::Command
    }
}

/// Where a value crosses, which decides what forms it may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Position {
    Param,
    Result,
    /// A field of a record, or a union's payload.
    Field,
    /// A field of options, as a property.
    Property,
}

impl<'a> Plan<'a> {
    pub(crate) fn new(index: &'a Index<'a>) -> Result<Self, String> {
        let mut plan = Self {
            index,
            types: Vec::new(),
            functions: Vec::new(),
            streams: Vec::new(),
            decoded: BTreeSet::new(),
            encoded: BTreeSet::new(),
            skipped: Vec::new(),
        };
        for def in &index.api.types {
            match plan.shape(def) {
                Ok(Some(shape)) => plan.types.push(Type { def, shape }),
                Ok(None) => {}
                Err(reason) => plan.skipped.push((&def.id, reason)),
            }
        }
        for function in &index.api.functions {
            let saved = (plan.decoded.clone(), plan.encoded.clone(), plan.streams.len());
            match plan.function(function) {
                Ok(function) => plan.functions.push(function),
                Err(reason) => {
                    (plan.decoded, plan.encoded) = (saved.0, saved.1);
                    plan.streams.truncate(saved.2);
                    plan.skipped.push((&function.id, reason));
                }
            }
        }
        plan.check_symbols()?;
        Ok(plan)
    }

    /// The type that the binding declares for `id`, if any.
    pub(crate) fn ty(&self, id: &str) -> Option<Type<'a>> {
        self.types.iter().find(|ty| ty.def.id == id).copied()
    }

    /// The functions of `owner`, or the free functions, in the model's
    /// order.
    pub(crate) fn functions_of(&self, owner: Option<&str>) -> impl Iterator<Item = &GFunction<'a>> {
        self.functions.iter().filter(move |function| function.model.owner.as_deref() == owner)
    }

    /// The function that the binding declares for `id`, if any.
    pub(crate) fn function_of(&self, id: &str) -> Option<&GFunction<'a>> {
        self.functions.iter().find(|function| function.model.id == id)
    }

    /// The stream class of the item record `item`.
    pub(crate) fn stream_class(&self, item: &str) -> Option<&StreamClass<'a>> {
        self.streams.iter().find(|class| class.item.id == item)
    }

    /// The shape of `def`, `None` for a type that has no declaration of its
    /// own, such as a callback, or why the binding leaves it out.
    fn shape(&self, def: &'a TypeDef) -> Result<Option<Shape>, String> {
        let unsupported = |what: &str| Err(format!("the GObject emitter generates no form for {what} yet"));
        Ok(Some(match &def.kind {
            TypeKind::Object { .. } => Shape::Class,
            TypeKind::Enum { .. } => Shape::Enum,
            TypeKind::Flags { repr: Repr::U32, .. } => Shape::Flags,
            TypeKind::Flags { repr: Repr::U64, .. } => {
                return unsupported("flags of 64 bits, which a GFlags can't hold");
            }
            TypeKind::Record { sized, fields } => {
                for field in fields {
                    self.check(&field.ty, Position::Field)
                        .map_err(|reason| format!("its field `{}` is {reason}", field.name))?;
                }
                if !sized && fields.iter().all(|field| self.plain(&field.ty)) { Shape::Plain } else { Shape::Record }
            }
            TypeKind::Options { sized: true, fields } => {
                for field in fields.iter().filter(|field| !supplied(self.index, &field.ty)) {
                    self.check(&field.ty, Position::Property)
                        .map_err(|reason| format!("its field `{}` is {reason}", field.name))?;
                }
                Shape::Options
            }
            TypeKind::Options { sized: false, .. } => return unsupported("options inside other values"),
            TypeKind::Union { variants, .. } => {
                for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                    self.check(payload, Position::Field).map_err(|reason| format!("a payload is {reason}"))?;
                }
                Shape::Union
            }
            TypeKind::Newtype { .. } => return unsupported("newtypes"),
            TypeKind::Callback { .. } | TypeKind::Registration { .. } => return Ok(None),
        }))
    }

    /// Whether a value of `ty` is a plain value that a boxed struct holds
    /// as a public field: a number, an enum, flags, or a plain record.
    fn plain(&self, ty: &TypeRef) -> bool {
        match ty {
            TypeRef::Prim(prim) => *prim != Prim::Usize,
            TypeRef::Ref(id) => match self.index.ty(id).map(|def| &def.kind) {
                Ok(TypeKind::Enum { .. } | TypeKind::Flags { repr: Repr::U32, .. }) => true,
                Ok(TypeKind::Record { sized: false, fields }) => fields.iter().all(|field| self.plain(&field.ty)),
                _ => false,
            },
            _ => false,
        }
    }

    /// Fails with why the binding can't carry a value of `ty` at
    /// `position` yet.
    fn check(&self, ty: &TypeRef, position: Position) -> Result<(), String> {
        let unsupported = |what: &str| Err(format!("{what}, which the GObject emitter generates no form for yet"));
        if position == Position::Property {
            let inner = match ty {
                TypeRef::Optional(inner) => &**inner,
                ty => ty,
            };
            let held = match inner {
                TypeRef::Prim(_) | TypeRef::String | TypeRef::Json => true,
                TypeRef::List(item) => {
                    !matches!(&**item, TypeRef::Prim(Prim::Bool | Prim::I8 | Prim::Usize))
                        && matches!(&**item, TypeRef::Prim(_) | TypeRef::String)
                        && !matches!(ty, TypeRef::Optional(_))
                }
                TypeRef::Ref(id) => matches!(self.index.ty(id)?.kind, TypeKind::Object { .. }),
                _ => false,
            };
            if !held {
                return unsupported("a property of this kind");
            }
        }
        match ty {
            TypeRef::Prim(_) | TypeRef::String | TypeRef::Json | TypeRef::Bytes => Ok(()),
            TypeRef::List(item) => match &**item {
                TypeRef::Prim(Prim::Bool) => unsupported("a list of booleans"),
                TypeRef::Prim(_) | TypeRef::String => Ok(()),
                _ => unsupported("a list of values other than numbers and text"),
            },
            TypeRef::Optional(inner) => match &**inner {
                TypeRef::String | TypeRef::Json => Ok(()),
                TypeRef::Prim(_) if matches!(position, Position::Field | Position::Property) => Ok(()),
                TypeRef::Ref(id) => match self.index.ty(id)?.kind {
                    TypeKind::Object { .. } => self.check(inner, position),
                    TypeKind::Record { .. } | TypeKind::Union { .. } if position != Position::Param => {
                        self.check(inner, position)
                    }
                    TypeKind::Enum { .. } | TypeKind::Flags { .. }
                        if matches!(position, Position::Field | Position::Property) =>
                    {
                        self.check(inner, position)
                    }
                    _ => unsupported("an optional value of this kind"),
                },
                _ => unsupported("an optional value of this kind"),
            },
            TypeRef::Ref(id) => {
                let def = self.index.ty(id)?;
                match &def.kind {
                    TypeKind::Object { .. } | TypeKind::Enum { .. } | TypeKind::Flags { repr: Repr::U32, .. } => Ok(()),
                    TypeKind::Record { .. } | TypeKind::Union { .. } => self
                        .shape(def)
                        .map(drop)
                        .map_err(|reason| format!("`{id}`, whose {}", reason.strip_prefix("its ").unwrap_or(&reason))),
                    _ => unsupported(&format!("the {} `{id}`", kind_name(&def.kind))),
                }
            }
            TypeRef::NativePointer | TypeRef::NativeId(_) | TypeRef::WebObject => unsupported("a platform object"),
            TypeRef::ErrorKind => unsupported("an error kind"),
            TypeRef::Wake => unsupported("a wake"),
            TypeRef::Completion(_) | TypeRef::Started(_) => unsupported("a completion inside a value"),
        }
    }

    fn function(&mut self, function: &'a Function) -> Result<GFunction<'a>, String> {
        let index = self.index;
        let unsupported = |what: &str| Err(format!("the GObject emitter generates no form for {what} yet"));
        if function.consumes || function.params.iter().any(|param| param.pass == Pass::Consumed) {
            return unsupported("a call that consumes an object");
        }
        if function.thread_bound || function.after_release || function.retires {
            return unsupported("a thread-bound, after-release or retiring method");
        }
        if let Some(owner) = &function.owner
            && !self.ty(owner).is_some_and(|ty| ty.shape == Shape::Class)
        {
            return unsupported("a function of an object that the binding leaves out");
        }
        if let Some(owner) = &function.owner
            && matches!(index.ty(owner)?.kind, TypeKind::Object { phases: Phases::One })
            && index.ty(owner)?.c.release.as_ref().is_some_and(|release| *release != mln_ffi_model::c::release(owner))
        {
            return unsupported("a function of an object that a scope holds");
        }
        let mut params = Vec::new();
        let mut stream = None;
        for param in &function.params {
            let def = match &param.ty {
                TypeRef::Ref(id) => Some(index.ty(id)?),
                _ => None,
            };
            match def.map(|def| (def, &def.kind)) {
                Some((def, TypeKind::Options { .. })) => {
                    if self.ty(&def.id).is_none() {
                        return Err(format!("its options `{}` have no GObject form yet", def.id));
                    }
                    params.push(GParam::Options { param, def });
                }
                Some((def, TypeKind::Registration { callback, fields, revoke, .. })) => {
                    let callback = index.ty(callback)?;
                    let TypeKind::Callback { stream: Some(callback_stream), returns: None, .. } = &callback.kind else {
                        return unsupported("a callback other than a stream's");
                    };
                    if stream.is_some() {
                        return unsupported("two stream callbacks");
                    }
                    for field in fields {
                        self.check(&field.ty, Position::Param)
                            .map_err(|reason| format!("its registration's field `{}` is {reason}", field.name))?;
                    }
                    let revoke = match revoke {
                        Some(revoke) => {
                            let revoke = index
                                .function(revoke)
                                .ok_or_else(|| format!("`{}`'s `revoke` `{revoke}` isn't a function", def.id))?;
                            if revoke.owner.is_some()
                                && (revoke.owner != function.owner || function.role != Role::Method)
                            {
                                return unsupported("a revocation that is a method of another object");
                            }
                            Some(revoke)
                        }
                        None => None,
                    };
                    let item = index.ty(&callback_stream.item)?;
                    if self.ty(&item.id).is_none() {
                        return Err(format!("its stream's item `{}` has no GObject form yet", item.id));
                    }
                    stream = Some((callback, callback_stream, revoke, item));
                    params.push(GParam::Registration { param, def, callback, fields });
                }
                Some((def, TypeKind::Callback { .. })) => {
                    return Err(format!("it takes the bare callback `{}`", def.id));
                }
                _ => {
                    self.check(&param.ty, Position::Param)
                        .map_err(|reason| format!("its parameter `{}` is {reason}", param.name))?;
                    params.push(GParam::Value(param));
                }
            }
        }
        let returns = match (&function.result, stream) {
            (None, Some((_, stream, revoke, _))) => Returns::Stream { stream, revoke, command: false },
            (Some(TypeRef::Completion(None)), Some((_, stream, revoke, _)))
                if function.execution == Execution::Command =>
            {
                Returns::Stream { stream, revoke, command: true }
            }
            (Some(_), Some(_)) => return unsupported("a stream callback with a result but a command's"),
            (None, None) => Returns::Nothing,
            (Some(TypeRef::Completion(None)), None) if function.role == Role::Dispose => {
                return unsupported("a dispose whose teardown ends later");
            }
            (Some(TypeRef::Completion(value)), None) => {
                if let Some(value) = value {
                    self.check(value, Position::Result)
                        .map_err(|reason| format!("its completion's value is {reason}"))?;
                }
                Returns::Completion(value.as_deref())
            }
            (Some(TypeRef::Started(_)), None) => return unsupported("a started object"),
            (Some(result), None) => {
                if !matches!(function.role, Role::Constructor) {
                    self.check(result, Position::Result).map_err(|reason| format!("its result is {reason}"))?;
                }
                Returns::Value(result)
            }
        };
        if let Returns::Stream { .. } = returns
            && let Some((_, _, _, item)) = stream
        {
            self.encode(&TypeRef::Ref(item.id.clone()));
            if self.stream_class(&item.id).is_none() {
                self.streams.push(StreamClass { item });
            }
        }
        for param in &params {
            match param {
                GParam::Value(param) => self.decode(&param.ty),
                GParam::Options { def, .. } => {
                    if let TypeKind::Options { fields, .. } = &def.kind {
                        for field in fields {
                            self.decode(&field.ty);
                        }
                    }
                }
                GParam::Registration { fields, .. } => {
                    for field in *fields {
                        self.decode(&field.ty);
                    }
                }
            }
        }
        match returns {
            Returns::Value(ty) | Returns::Completion(Some(ty)) => self.encode(ty),
            _ => {}
        }
        let throws = function.fallible
            || function.owner.is_some()
            || params.iter().any(|param| match param {
                GParam::Value(param) => !infallible(&param.ty),
                GParam::Options { .. } | GParam::Registration { .. } => true,
            });
        Ok(GFunction { model: function, symbol: symbol(function), params, returns, throws })
    }

    /// Records the records and unions that values of `ty` hold as decoded.
    fn decode(&mut self, ty: &TypeRef) {
        let mut found = BTreeSet::new();
        self.walk(ty, &mut found);
        self.decoded.extend(found);
    }

    /// Records the records and unions that values of `ty` hold as encoded.
    fn encode(&mut self, ty: &TypeRef) {
        let mut found = BTreeSet::new();
        self.walk(ty, &mut found);
        self.encoded.extend(found);
    }

    fn walk(&self, ty: &TypeRef, found: &mut BTreeSet<&'a str>) {
        match ty {
            TypeRef::List(item) | TypeRef::Optional(item) | TypeRef::Completion(Some(item)) => self.walk(item, found),
            TypeRef::Ref(id) => {
                let Ok(def) = self.index.ty(id) else { return };
                match &def.kind {
                    TypeKind::Record { fields, .. } => {
                        if found.insert(def.id.as_str()) {
                            for field in fields {
                                self.walk(&field.ty, found);
                            }
                        }
                    }
                    TypeKind::Union { variants, .. } if found.insert(def.id.as_str()) => {
                        for payload in variants.iter().filter_map(|variant| variant.payload.as_ref()) {
                            self.walk(payload, found);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    /// Fails when two declarations would take one C symbol.
    fn check_symbols(&self) -> Result<(), String> {
        let mut seen = BTreeSet::new();
        let mut take = |symbol: String| {
            if seen.insert(symbol.clone()) {
                Ok(())
            } else {
                Err(format!("two declarations take the C symbol `{symbol}`"))
            }
        };
        for ty in &self.types {
            take(format!("{}_get_type", names::symbol(&ty.def.id)))?;
        }
        for function in &self.functions {
            if function.is_async() {
                take(format!("{}_async", function.symbol))?;
                take(format!("{}_finish", function.symbol))?;
            } else {
                take(function.symbol.clone())?;
            }
        }
        Ok(())
    }
}

/// Whether a parameter of `ty` crosses without a check that can fail: a
/// number or a boolean.
fn infallible(ty: &TypeRef) -> bool {
    matches!(ty, TypeRef::Prim(_))
}

/// The C symbol of `function`: its owner's or module's prefix, then its
/// name, or the name of the stream that it returns.
fn symbol(function: &Function) -> String {
    let name = function.stream_name.as_deref().unwrap_or(&function.name);
    match &function.owner {
        Some(owner) => format!("{}_{name}", names::symbol(owner)),
        None => format!("{}_{name}", names::symbol(&function.module)),
    }
}

/// Whether `ty` is an options field that the adapter fills itself, which
/// the binding doesn't expose: an `Option<Registration>`, which it leaves
/// none, as a host's callback can't run on a library thread while the
/// library waits for it.
pub(crate) fn supplied(index: &Index<'_>, ty: &TypeRef) -> bool {
    match ty {
        TypeRef::Optional(inner) => matches!(&**inner, TypeRef::Ref(id)
            if matches!(index.ty(id).map(|def| &def.kind), Ok(TypeKind::Registration { .. }))),
        _ => false,
    }
}

/// The kind's name in messages.
fn kind_name(kind: &TypeKind) -> &'static str {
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
