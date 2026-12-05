//! The binding surface in Python's shapes, which the Python modules and the
//! Rust adapter both follow, over the lowering that every direct Rust
//! adapter shares ([`crate::emit::adapter`]).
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
use mln_ffi_model::schema::{Doc, Execution, Function, Pass, TypeDef, TypeKind, TypeRef, Variant};

use super::names;
use crate::emit::adapter::{self, Lowered, Projected, Source};
pub(crate) use crate::emit::adapter::{
    Default, Delivery, ParamPlan, Returns, Shape, field_default, scoped, supplied, two_phase,
};

/// The Python form of the surface.
pub(crate) type Plan<'a> = adapter::Plan<'a, PyFunction<'a>>;

/// A Python argument of a function.
pub(crate) struct Arg<'a> {
    pub(crate) name: String,
    pub(crate) ty: TypeRef,
    pub(crate) pass: Pass,
    pub(crate) keyword: bool,
    pub(crate) default: Default,
    pub(crate) doc: Option<&'a Doc>,
}

/// A function as Python calls it.
pub(crate) struct PyFunction<'a> {
    pub(crate) model: &'a Function,
    pub(crate) name: String,
    pub(crate) shape: Shape,
    /// The positional arguments, then the keyword-only ones.
    pub(crate) args: Vec<Arg<'a>>,
    /// How each parameter is made, by its arguments' indices in
    /// [`PyFunction::args`].
    pub(crate) params: Vec<ParamPlan<'a, usize>>,
    pub(crate) returns: Returns<'a>,
}

impl<'a> Projected<'a> for PyFunction<'a> {
    fn model(&self) -> &'a Function {
        self.model
    }

    fn params(&self) -> &[ParamPlan<'a, usize>] {
        &self.params
    }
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
        for module in &index.api.modules {
            names::check_module(&module.name)?;
        }
        let plan = Self::lower(index, "Python", project);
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
}

/// `lowered` in Python's shapes: its positional arguments, the value
/// parameters and rules, then its keyword-only ones, the options' and
/// registrations' fields and the optional parameters.
fn project(lowered: Lowered<'_>) -> Result<PyFunction<'_>, String> {
    let Lowered { model, shape, inputs, params, returns } = lowered;
    let keyword = |source: Source, default: Default| match source {
        Source::Param => default == Default::None,
        Source::Field => true,
        Source::Rules => false,
    };
    let mut order: Vec<usize> = (0..inputs.len()).collect();
    order.sort_by_key(|&input| keyword(inputs[input].source, inputs[input].default));
    let mut slots = vec![0; inputs.len()];
    for (arg, &input) in order.iter().enumerate() {
        slots[input] = arg;
    }
    let mut args: Vec<Option<Arg<'_>>> = inputs
        .into_iter()
        .map(|input| {
            Some(Arg {
                name: names::snake(input.name),
                ty: input.ty,
                pass: input.pass,
                keyword: keyword(input.source, input.default),
                default: input.default,
                doc: input.doc,
            })
        })
        .collect();
    let args: Vec<Arg<'_>> = order.iter().filter_map(|&input| args[input].take()).collect();
    let mut seen = BTreeSet::new();
    for arg in &args {
        if !seen.insert(arg.name.as_str()) {
            return Err(format!("`{}` takes two arguments named `{}` in Python", model.id, arg.name));
        }
        if ADAPTER_NAMES.contains(&arg.name.as_str()) || arg.name.starts_with("param_") {
            return Err(format!(
                "`{}`: the Python binding declares `{}` itself, so no argument can take its name",
                model.id, arg.name
            ));
        }
    }
    let params = params.into_iter().map(|param| param.map(|input| slots[input])).collect();
    let name = match (shape, &model.stream_name) {
        (Shape::Class, _) => "__init__".to_owned(),
        // A function that returns a stream is named for it.
        (_, Some(stream)) => names::snake(stream),
        (_, None) => names::snake(&model.name),
    };
    Ok(PyFunction { model, name, shape, args, params, returns })
}

/// The names that a method declares beside its arguments, in Python or in
/// the adapter's Rust, which also declares `param_<name>` for each options
/// or registration parameter.
const ADAPTER_NAMES: &[&str] =
    &["self", "slf", "py", "object", "started", "result", "created", "sender", "stream", "revoked", "value"];

/// The snake-case id that a class name would be the type of.
fn names_id(class: &str) -> String {
    mln_ffi_model::naming::snake(class)
}
