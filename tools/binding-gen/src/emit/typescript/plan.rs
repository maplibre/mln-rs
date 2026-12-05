//! The binding surface in TypeScript's shapes, which the TypeScript modules
//! and the Rust adapter both follow, over the lowering that every direct
//! Rust adapter shares ([`crate::emit::adapter`]).
//!
//! - An object is a class. Its one constructor is `new`, and several
//!   constructors, or one that returns a started object, are static
//!   functions. A module's free functions are the methods of its namespace
//!   object, such as `log`.
//! - A parameter is a positional argument, in the model's order: a value,
//!   options as one object of their fields, and a registration's fields as
//!   one object too, after the rules that a synchronous callback gives way
//!   to. Options or fields that all have defaults may be left out.
//! - A function whose result is a completion returns a `Promise`. A command
//!   is sent as it's called; a query or operation takes a trailing
//!   `{ signal }`, whose abort rejects the promise and drops the value. A
//!   function that returns a started object resolves with the object once
//!   it's ready.
//! - A stream callback's calls are the function's result, a `Stream` of its
//!   items, which the function is named for.
//! - A function that has no TypeScript form yet is left out, and the API
//!   dump lists it with the reason.

use std::collections::BTreeSet;

use mln_ffi_model::index::Index;
use mln_ffi_model::schema::{Doc, Execution, Function, Pass, TypeDef, TypeKind, TypeRef, Variant};

use super::names;
use crate::emit::adapter::{self, Lowered, Projected};
pub(crate) use crate::emit::adapter::{Default, Delivery, ParamPlan, Returns, Shape, field_default, scoped, two_phase};

/// The TypeScript form of the surface.
pub(crate) type Plan<'a> = adapter::Plan<'a, TsFunction<'a>>;

/// What a TypeScript argument holds.
#[derive(Clone, Debug)]
pub(crate) enum ArgType<'a> {
    /// A value of a parameter.
    Value(TypeRef),
    /// An options parameter, as one object of its fields.
    Options(&'a TypeDef),
    /// A registration's fields, as one object.
    Registration(&'a TypeDef),
    /// The rules that a synchronous callback gives way to.
    Rules(&'a TypeDef),
}

/// A TypeScript argument of a function.
pub(crate) struct Arg<'a> {
    pub(crate) name: String,
    pub(crate) ty: ArgType<'a>,
    /// Whether the argument may be left out: none, or options whose fields
    /// all have defaults.
    pub(crate) optional: bool,
    pub(crate) pass: Pass,
    pub(crate) doc: Option<&'a Doc>,
}

/// A function as TypeScript calls it.
pub(crate) struct TsFunction<'a> {
    pub(crate) model: &'a Function,
    /// The method's or function's name, or `constructor`.
    pub(crate) name: String,
    /// The function's name in the native table: its C symbol without
    /// `mln_`, which is unique across the surface.
    pub(crate) native: String,
    pub(crate) shape: Shape,
    pub(crate) args: Vec<Arg<'a>>,
    /// How each parameter is made, by its argument's index in
    /// [`TsFunction::args`]: options' and registrations' fields all take
    /// their object's.
    pub(crate) params: Vec<ParamPlan<'a, usize>>,
    pub(crate) returns: Returns<'a>,
}

impl<'a> Projected<'a> for TsFunction<'a> {
    fn model(&self) -> &'a Function {
        self.model
    }

    fn params(&self) -> &[ParamPlan<'a, usize>] {
        &self.params
    }
}

impl TsFunction<'_> {
    /// Whether the call returns a promise.
    pub(crate) fn is_async(&self) -> bool {
        matches!(self.returns, Returns::Completion(_) | Returns::Started(_))
    }

    /// Whether the call sends a command and returns the promise of its
    /// completion.
    pub(crate) fn is_command(&self) -> bool {
        matches!(self.returns, Returns::Completion(_)) && self.model.execution == Execution::Command
    }

    /// Whether the call takes a trailing `{ signal }`: a query or operation
    /// whose value an abort drops. A command, a teardown and a function
    /// that starts an object take none, as an abort couldn't undo work that
    /// was sent.
    pub(crate) fn is_abortable(&self) -> bool {
        matches!(self.returns, Returns::Completion(_))
            && matches!(self.model.execution, Execution::Query | Execution::Operation)
    }

    /// The index of the first argument after which every argument may be
    /// left out, which TypeScript marks optional (`?`).
    pub(crate) fn optional_from(&self) -> usize {
        self.args.iter().rposition(|arg| !arg.optional).map_or(0, |last| last + 1)
    }
}

/// How a union's variant holds its payload in TypeScript.
#[derive(Clone, Copy, Debug)]
pub(crate) enum VariantShape<'a> {
    /// No payload: `{ kind }` alone.
    Unit,
    /// A record's or options' fields beside `kind`.
    Flat(&'a TypeDef),
    /// The payload as `value`, for a payload that isn't a record or
    /// options, or that has a field named `kind` itself.
    Value,
}

impl<'a> Plan<'a> {
    pub(crate) fn new(index: &'a Index<'a>) -> Result<Self, String> {
        for def in &index.api.types {
            names::check_type(&def.id)?;
        }
        let mut modules = BTreeSet::new();
        for module in &index.api.modules {
            if !modules.insert(names::module(&module.name)) {
                return Err(format!("two modules take TypeScript's name `{}`", names::module(&module.name)));
            }
        }
        Ok(Self::lower(index, "TypeScript", |lowered| project(index, lowered)))
    }

    /// How `variant` holds its payload.
    pub(crate) fn variant_shape(&self, variant: &Variant) -> VariantShape<'a> {
        variant_shape(self.index, variant)
    }
}

/// How `variant` holds its payload.
pub(crate) fn variant_shape<'a>(index: &Index<'a>, variant: &Variant) -> VariantShape<'a> {
    let Some(payload) = &variant.payload else { return VariantShape::Unit };
    if let TypeRef::Ref(id) = payload
        && let Ok(def) = index.ty(id)
        && let TypeKind::Record { fields, .. } | TypeKind::Options { fields, .. } = &def.kind
        && !fields.iter().any(|field| field.name == "kind")
    {
        return VariantShape::Flat(def);
    }
    VariantShape::Value
}

/// The names that a generated function declares beside its arguments.
const ADAPTER_NAMES: &[&str] = &["native", "signal", "abortable", "teardown"];

/// `lowered` in TypeScript's shapes.
fn project<'a>(index: &Index<'a>, lowered: Lowered<'a>) -> Result<TsFunction<'a>, String> {
    let Lowered { model, shape, inputs, params, returns } = lowered;
    let mut args: Vec<Arg<'a>> = Vec::new();
    let mut slots = vec![usize::MAX; inputs.len()];
    for param in &params {
        match param {
            ParamPlan::Value { arg } => {
                let input = &inputs[*arg];
                slots[*arg] = args.len();
                args.push(Arg {
                    name: names::param(input.name),
                    ty: ArgType::Value(input.ty.clone()),
                    optional: input.default == Default::None,
                    pass: input.pass,
                    doc: input.doc,
                });
            }
            ParamPlan::Options { name, def, fields } => {
                for (_, input) in fields {
                    slots[*input] = args.len();
                }
                args.push(Arg {
                    name: names::param(name),
                    ty: ArgType::Options(def),
                    optional: fields.iter().all(|(field, _)| field_default(index, field) != Default::Required),
                    pass: Pass::Owned,
                    doc: Some(&def.doc),
                });
            }
            ParamPlan::Registration { name, def, delivery, fields, .. } => {
                if let Delivery::Rules { def: rules, arg } = delivery {
                    slots[*arg] = args.len();
                    args.push(Arg {
                        name: "rules".to_owned(),
                        ty: ArgType::Rules(rules),
                        optional: false,
                        pass: Pass::Owned,
                        doc: Some(&rules.doc),
                    });
                }
                if !fields.is_empty() {
                    for (_, input) in fields {
                        slots[*input] = args.len();
                    }
                    args.push(Arg {
                        name: names::param(name),
                        ty: ArgType::Registration(def),
                        optional: fields.iter().all(|(field, _)| field_default(index, field) != Default::Required),
                        pass: Pass::Owned,
                        doc: None,
                    });
                }
            }
        }
    }
    // An argument that may be left out comes after those that can't, so
    // that a call leaves it out rather than passes `undefined`.
    let required_end = args.iter().rposition(|arg| !arg.optional).map_or(0, |last| last + 1);
    let mut order: Vec<usize> = (0..required_end).filter(|&index| !args[index].optional).collect();
    order.extend((0..required_end).filter(|&index| args[index].optional));
    order.extend(required_end..args.len());
    let mut moved = vec![0; args.len()];
    for (to, &from) in order.iter().enumerate() {
        moved[from] = to;
    }
    let mut taken: Vec<Option<Arg<'a>>> = args.into_iter().map(Some).collect();
    let args: Vec<Arg<'a>> = order.iter().filter_map(|&from| taken[from].take()).collect();
    for slot in slots.iter_mut().filter(|slot| **slot != usize::MAX) {
        *slot = moved[*slot];
    }
    let mut seen = BTreeSet::new();
    for arg in &args {
        if !seen.insert(arg.name.as_str()) {
            return Err(format!("`{}` takes two arguments named `{}` in TypeScript", model.id, arg.name));
        }
        if ADAPTER_NAMES.contains(&arg.name.as_str()) {
            return Err(format!(
                "`{}`: the TypeScript binding declares `{}` itself, so no argument can take its name",
                model.id, arg.name
            ));
        }
    }
    let params = params.into_iter().map(|param| param.map(|input| slots[input])).collect();
    let name = match (shape, &model.stream_name) {
        (Shape::Class, _) => "constructor".to_owned(),
        // A function that returns a stream is named for it.
        (_, Some(stream)) => names::camel(stream),
        (_, None) => names::camel(&model.name),
    };
    let native = model.c.strip_prefix("mln_").unwrap_or(&model.c).to_owned();
    Ok(TsFunction { model, name, native, shape, args, params, returns })
}
