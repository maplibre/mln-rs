//! The binding surface in `GObject`'s shapes, which the header and the Rust
//! adapter both follow, over the lowering that every direct Rust adapter
//! shares ([`crate::emit::adapter`]).
//!
//! - An object is a final `GObject` class, and options a final class of one
//!   property for each field that a host gives, whether a call takes them
//!   or returns them. A property's list of records of numbers is a
//!   `GVariant` array of tuples.
//! - A record of plain values that never grows, such as a point, is a boxed
//!   struct with public fields; any other record is an opaque boxed type
//!   with a constructor of its fields and a getter for each.
//! - A union is an opaque boxed type with a constructor of each variant, its
//!   kind as an enum and a getter of each variant's payload. A variant whose
//!   payload has no form, such as a web host's object, keeps its kind but
//!   has no constructor or getter.
//! - Enums are `GEnum`s, flags of 32 bits `GFlags`, an error kind the codes
//!   of the error domain, and a newtype its inner value.
//! - A platform object's pointer is a `gpointer`, and its ID an integer.
//! - A function whose result is a completion, or a started object, is an
//!   `_async` and `_finish` pair, as `GIO`'s are. A function that takes a
//!   stream callback's registration returns a stream class of the callback's
//!   items in its place, which the function is named for, and a synchronous
//!   callback gives way to its rules, a parameter of their own.
//! - A function or type that has no `GObject` form yet is left out, and the
//!   header's API dump lists it with the reason.
//!
//! [`Plan::decoded`] and [`Plan::encoded`] are the types whose values cross
//! into Rust and out of it, which the adapter converts.

use std::collections::BTreeSet;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::{Execution, Field, Function, Prim, Repr, Role, TypeDef, TypeKind, TypeRef};

use super::names;
use crate::emit::adapter::{self, Lowered, Projected};
pub(crate) use crate::emit::adapter::{Delivery, Input, ParamPlan, Returns, scoped, supplied};

/// The `GObject` form of the surface.
pub(crate) struct Plan<'a> {
    pub(crate) index: &'a Index<'a>,
    /// The types that the binding declares, in the model's order.
    pub(crate) types: Vec<Type<'a>>,
    pub(crate) functions: Vec<GFunction<'a>>,
    /// The stream classes, by their items' record, in the order that the
    /// functions that return them come.
    pub(crate) streams: Vec<StreamClass<'a>>,
    /// The types whose values cross from a host into Rust.
    pub(crate) decoded: BTreeSet<&'a str>,
    /// The types whose values cross from Rust to a host.
    pub(crate) encoded: BTreeSet<&'a str>,
    /// The types and functions, and the fields and variants, left out, by
    /// id, with the reason.
    pub(crate) skipped: Vec<(String, String)>,
    /// Whether a value that crosses from a host holds an error kind.
    pub(crate) decodes_error_kind: bool,
    /// The options that a function takes as a parameter of their own,
    /// rather than inside another value.
    pub(crate) taken_options: BTreeSet<&'a str>,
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

/// A function as `GObject` calls it.
pub(crate) struct GFunction<'a> {
    pub(crate) model: &'a Function,
    /// Its C symbol, without the `_async` and `_finish` of a completion.
    pub(crate) symbol: String,
    /// The values that the host gives, in the parameters' order: a
    /// parameter's, a registration's field's, or its rules.
    pub(crate) inputs: Vec<Input<'a>>,
    /// How each parameter is made, by its inputs' indices in
    /// [`GFunction::inputs`]. An options parameter is one C parameter of
    /// its class, whatever its fields.
    pub(crate) params: Vec<ParamPlan<'a, usize>>,
    pub(crate) returns: Returns<'a>,
    /// Whether it takes a `GError` location: everything but an infallible
    /// free function of plain values.
    pub(crate) throws: bool,
}

impl<'a> Projected<'a> for GFunction<'a> {
    fn model(&self) -> &'a Function {
        self.model
    }

    fn params(&self) -> &[ParamPlan<'a, usize>] {
        &self.params
    }
}

impl GFunction<'_> {
    /// Whether the call is an `_async` and `_finish` pair.
    pub(crate) fn is_async(&self) -> bool {
        matches!(self.returns, Returns::Completion(_) | Returns::Started(_))
    }

    /// Whether the call sends a command before it returns.
    pub(crate) fn is_command(&self) -> bool {
        self.model.execution == Execution::Command
    }

    /// The object that the function is a method of: its receiver.
    pub(crate) fn receiver(&self) -> Option<&str> {
        match (&self.model.owner, self.model.role) {
            (Some(owner), Role::Method | Role::Release | Role::Dispose) => Some(owner),
            _ => None,
        }
    }
}

/// Where a value crosses, which decides what forms it may take.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Position {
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
            decodes_error_kind: false,
            taken_options: BTreeSet::new(),
        };
        for def in &index.api.types {
            match plan.shape(def) {
                Ok(Some(shape)) => plan.types.push(Type { def, shape }),
                Ok(None) => {}
                Err(reason) => plan.skipped.push((def.id.clone(), reason)),
            }
        }
        // The parts of a declared type that have no form of their own.
        for ty in &plan.types {
            match &ty.def.kind {
                TypeKind::Options { fields, .. } => {
                    for field in fields.iter().filter(|field| !supplied(index, &field.ty)) {
                        if let Err(reason) = plan.check(&field.ty, Position::Property) {
                            plan.skipped
                                .push((format!("{}.{}", ty.def.id, field.name), format!("its property is {reason}")));
                        }
                    }
                }
                TypeKind::Union { variants, .. } => {
                    for variant in variants {
                        if let Some(payload) = &variant.payload
                            && let Err(reason) = plan.check(payload, Position::Field)
                        {
                            plan.skipped
                                .push((format!("{}.{}", ty.def.id, variant.name), format!("its payload is {reason}")));
                        }
                    }
                }
                _ => {}
            }
        }
        let lowered = adapter::Plan::lower(index, "GObject", |lowered| plan.project(lowered));
        plan.functions = lowered.functions;
        plan.decoded = lowered.decoded;
        plan.encoded = lowered.encoded;
        plan.decodes_error_kind = lowered.error_kind.0;
        plan.skipped.extend(lowered.skipped.into_iter().map(|(id, reason)| (id.to_owned(), reason)));
        let mut streams: Vec<StreamClass<'a>> = Vec::new();
        for function in &plan.functions {
            if let Returns::Stream { stream, .. } = function.returns {
                let item = index.ty(&stream.item)?;
                if !streams.iter().any(|class| class.item.id == item.id) {
                    streams.push(StreamClass { item });
                }
            }
        }
        plan.streams = streams;
        (plan.decoded, plan.taken_options) = plan.reached();
        plan.check_symbols()?;
        Ok(plan)
    }

    /// The decoded types that a host's value reaches through the forms
    /// the binding gives them, which leave out the fields and variants that
    /// have none; and, in `taken_options`, the options that a function
    /// takes as a parameter.
    fn reached(&self) -> (BTreeSet<&'a str>, BTreeSet<&'a str>) {
        let index: &'a Index<'a> = self.index;
        let mut roots: Vec<&TypeRef> = Vec::new();
        let mut taken = BTreeSet::new();
        for function in &self.functions {
            for param in &function.params {
                match param {
                    ParamPlan::Value { arg } => roots.push(&function.inputs[*arg].ty),
                    ParamPlan::Options { def, .. } => {
                        taken.insert(def.id.as_str());
                    }
                    ParamPlan::Registration { fields, delivery, .. } => {
                        roots.extend(fields.iter().map(|(field, _)| &field.ty));
                        if let Delivery::Rules { def, .. } = delivery {
                            taken.insert(def.id.as_str());
                        }
                    }
                }
            }
        }
        for ty in &roots {
            let mut ty = *ty;
            while let TypeRef::Optional(inner) = ty {
                ty = inner;
            }
            if let TypeRef::Ref(id) = ty
                && let Ok(def) = index.ty(id)
            {
                taken.insert(def.id.as_str());
            }
        }
        let mut reached = BTreeSet::new();
        let mut stack = roots;
        let mut ids: Vec<&'a TypeDef> = taken.iter().filter_map(|id| index.ty(id).ok()).collect();
        loop {
            while let Some(ty) = stack.pop() {
                match ty {
                    TypeRef::Optional(inner) | TypeRef::List(inner) => stack.push(inner),
                    TypeRef::Ref(id) => ids.extend(index.ty(id).ok()),
                    _ => {}
                }
            }
            let Some(def) = ids.pop() else { break };
            if !reached.insert(def.id.as_str()) {
                continue;
            }
            match &def.kind {
                TypeKind::Record { fields, .. } => stack.extend(fields.iter().map(|field| &field.ty)),
                // A property's list of records crosses as `GVariant` tuples,
                // not as the records' boxed type.
                TypeKind::Options { fields, .. } => stack.extend(
                    fields
                        .iter()
                        .filter(|field| self.has_property(def, &field.name) && !self.tuple_list(&field.ty))
                        .map(|field| &field.ty),
                ),
                TypeKind::Union { variants, .. } => stack.extend(
                    variants
                        .iter()
                        .filter(|variant| self.has_variant(def, &variant.name))
                        .filter_map(|variant| variant.payload.as_ref()),
                ),
                TypeKind::Newtype { inner } => stack.push(inner),
                _ => {}
            }
        }
        let taken = taken
            .into_iter()
            .filter(|id| index.ty(id).is_ok_and(|def| matches!(def.kind, TypeKind::Options { .. })))
            .collect();
        (self.decoded.intersection(&reached).copied().collect(), taken)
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

    /// The inner type of the newtype `ty`, if it is one.
    pub(crate) fn newtype(&self, ty: &TypeRef) -> Option<(&'a TypeDef, &'a TypeRef)> {
        let TypeRef::Ref(id) = ty else { return None };
        let def = self.index.ty(id).ok()?;
        match &def.kind {
            TypeKind::Newtype { inner } => Some((def, inner)),
            _ => None,
        }
    }

    /// Whether the variant `name` of the union `def` has a form: its payload
    /// does, or it has none.
    pub(crate) fn has_variant(&self, def: &TypeDef, name: &str) -> bool {
        !self.skipped.iter().any(|(id, _)| *id == format!("{}.{name}", def.id))
    }

    /// Whether the options field `name` of `def` is a property.
    pub(crate) fn has_property(&self, def: &TypeDef, name: &str) -> bool {
        self.has_variant(def, name)
    }

    /// The shape of `def`, `None` for a type that has no declaration of its
    /// own, such as a callback or a newtype, or why the binding leaves it
    /// out.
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
            TypeKind::Options { .. } => Shape::Options,
            TypeKind::Union { .. } => Shape::Union,
            TypeKind::Newtype { inner } => {
                self.check(inner, Position::Field)?;
                return Ok(None);
            }
            TypeKind::Callback { .. } | TypeKind::Registration { .. } => return Ok(None),
        }))
    }

    /// The fields of the record `id` when a `GVariant` tuple holds its
    /// values, as an options property's list of them does: a record whose
    /// fields are all numbers or booleans that a `GVariant` holds whole.
    pub(crate) fn tuple(&self, id: &str) -> Option<&'a [Field]> {
        let TypeKind::Record { fields, .. } = &self.index.ty(id).ok()?.kind else { return None };
        fields
            .iter()
            .all(|field| matches!(field.ty, TypeRef::Prim(prim) if !matches!(prim, Prim::I8 | Prim::Usize)))
            .then_some(fields.as_slice())
    }

    /// Whether `ty`, or the list that it may hold, is a list of records that
    /// [`Plan::tuple`] holds.
    fn tuple_list(&self, ty: &TypeRef) -> bool {
        let ty = match ty {
            TypeRef::Optional(inner) => &**inner,
            ty => ty,
        };
        matches!(ty, TypeRef::List(item) if matches!(&**item, TypeRef::Ref(id) if self.tuple(id).is_some()))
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
    pub(crate) fn check(&self, ty: &TypeRef, position: Position) -> Result<(), String> {
        let unsupported = |what: &str| Err(format!("{what}, which the GObject emitter generates no form for yet"));
        if let Some((def, inner)) = self.newtype(ty) {
            return self.check(inner, position).map_err(|reason| format!("the newtype `{}` of {reason}", def.id));
        }
        match ty {
            TypeRef::Prim(_) | TypeRef::String | TypeRef::Json | TypeRef::NativePointer | TypeRef::NativeId(_) => {
                Ok(())
            }
            TypeRef::ErrorKind if position == Position::Property => unsupported("an error kind as a property"),
            TypeRef::Bytes | TypeRef::ErrorKind => Ok(()),
            TypeRef::Wake if position == Position::Property => Ok(()),
            TypeRef::Wake => unsupported("a wake outside options"),
            TypeRef::List(item) => {
                let item = self.newtype(item).map_or(&**item, |(_, inner)| inner);
                match item {
                    TypeRef::Prim(_) | TypeRef::String => Ok(()),
                    TypeRef::Ref(id) if position == Position::Property && self.tuple(id).is_some() => Ok(()),
                    _ if position == Position::Property => {
                        unsupported("a list of values other than numbers, text and records of numbers")
                    }
                    TypeRef::ErrorKind | TypeRef::NativePointer | TypeRef::NativeId(_) => Ok(()),
                    TypeRef::Ref(id) => match &self.index.ty(id)?.kind {
                        TypeKind::Object { .. } | TypeKind::Enum { .. } | TypeKind::Flags { repr: Repr::U32, .. } => {
                            Ok(())
                        }
                        TypeKind::Record { .. } | TypeKind::Union { .. } => self.check(item, position),
                        _ => unsupported("a list of values of this kind"),
                    },
                    _ => unsupported("a list of values of this kind"),
                }
            }
            TypeRef::Optional(inner) => {
                let inner = self.newtype(inner).map_or(&**inner, |(_, inner)| inner);
                match inner {
                    TypeRef::List(item) if position == Position::Property && **item != TypeRef::String => {
                        self.check(inner, position)
                    }
                    TypeRef::List(_) => unsupported("an optional list"),
                    TypeRef::Optional(_) | TypeRef::Bytes => unsupported("an optional value of this kind"),
                    TypeRef::Ref(id)
                        if matches!(self.index.ty(id)?.kind, TypeKind::Options { .. })
                            && position != Position::Property =>
                    {
                        unsupported("optional options inside a value")
                    }
                    inner => self.check(inner, position),
                }
            }
            TypeRef::Ref(id) => {
                let def = self.index.ty(id)?;
                match &def.kind {
                    TypeKind::Object { .. }
                    | TypeKind::Enum { .. }
                    | TypeKind::Flags { repr: Repr::U32, .. }
                    | TypeKind::Options { .. } => Ok(()),
                    TypeKind::Record { .. } | TypeKind::Union { .. } => match self.shape(def) {
                        Ok(_) => Ok(()),
                        Err(reason) => Err(format!("`{id}`, whose {}", reason.strip_prefix("its ").unwrap_or(&reason))),
                    },
                    _ => unsupported(&format!("the {} `{id}`", adapter::kind_name(&def.kind))),
                }
            }
            TypeRef::WebObject => unsupported("a web host's object"),
            TypeRef::Completion(_) | TypeRef::Started(_) => unsupported("a completion inside a value"),
        }
    }

    /// `lowered` in `GObject`'s shapes, or why it has none.
    fn project(&self, lowered: Lowered<'a>) -> Result<GFunction<'a>, String> {
        let Lowered { model: function, inputs, params, returns, .. } = lowered;
        let unsupported = |what: &str| Err(format!("the GObject emitter generates no form for {what} yet"));
        if let Some(owner) = &function.owner
            && !self.ty(owner).is_some_and(|ty| ty.shape == Shape::Class)
        {
            return unsupported("a function of an object that the binding leaves out");
        }
        for param in &params {
            match param {
                ParamPlan::Value { arg } => {
                    let input = &inputs[*arg];
                    self.check(&input.ty, Position::Param)
                        .map_err(|reason| format!("its parameter `{}` is {reason}", input.name))?;
                    if let TypeRef::Optional(inner) = &input.ty
                        && matches!(&**inner, TypeRef::Ref(id) if matches!(self.index.ty(id).map(|def| &def.kind), Ok(TypeKind::Options { .. })))
                    {
                        return unsupported("an optional options parameter");
                    }
                }
                ParamPlan::Options { def, .. } => {
                    if self.ty(&def.id).is_none() {
                        return Err(format!("its options `{}` have no GObject form yet", def.id));
                    }
                }
                ParamPlan::Registration { fields, delivery, .. } => {
                    for (field, _) in fields {
                        self.check(&field.ty, Position::Param)
                            .map_err(|reason| format!("its registration's field `{}` is {reason}", field.name))?;
                    }
                    match delivery {
                        Delivery::Stream(stream) => {
                            if self.ty(&stream.item).is_none() {
                                return Err(format!("its stream's item `{}` has no GObject form yet", stream.item));
                            }
                        }
                        Delivery::Rules { def, .. } => {
                            if self.ty(&def.id).is_none() {
                                return Err(format!("its rules `{}` have no GObject form yet", def.id));
                            }
                        }
                    }
                }
            }
        }
        match returns {
            Returns::Value(result) if function.role != Role::Constructor => {
                self.check(result, Position::Result).map_err(|reason| format!("its result is {reason}"))?;
            }
            Returns::Completion(Some(value)) => {
                self.check(value, Position::Result).map_err(|reason| format!("its completion's value is {reason}"))?;
            }
            Returns::Started(object) => {
                self.check(object, Position::Result).map_err(|reason| format!("its started object is {reason}"))?;
            }
            _ => {}
        }
        let throws = function.fallible
            || function.owner.is_some()
            || params.iter().any(|param| match param {
                ParamPlan::Value { arg } => !infallible(&inputs[*arg].ty),
                ParamPlan::Options { .. } | ParamPlan::Registration { .. } => true,
            });
        Ok(GFunction { model: function, symbol: symbol(function), inputs, params, returns, throws })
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
/// name, or the name of the stream that it returns. An object's `create`
/// constructor is its class's `_new`, which g-ir-scanner marks as a
/// constructor, and a dispose is `_release_in_background`, since `GObject`'s
/// `dispose` is the vfunc of every object, which Vala's classes inherit.
fn symbol(function: &Function) -> String {
    let name = match function.role {
        Role::Constructor if function.name == "create" => "new",
        Role::Dispose => "release_in_background",
        _ => function.stream_name.as_deref().unwrap_or(&function.name),
    };
    match &function.owner {
        Some(owner) => format!("{}_{name}", names::symbol(owner)),
        None => format!("{}_{name}", names::symbol(&function.module)),
    }
}
