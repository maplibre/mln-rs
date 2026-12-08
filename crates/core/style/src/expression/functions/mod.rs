//! The expression functions: the operators that the parser resolves by name
//! against a [`Functions`] value and that evaluate their already-parsed
//! arguments.
//!
//! A function has one or more overloads, each with its parameter and result
//! types, the inputs it reads ([`Dependency`]) and an evaluator. Parsing tries
//! a name's overloads in the order they were added. The expression syntax
//! (`let`, `match`, `case`, `interpolate` and the other forms that parse their
//! own arguments) isn't a function and can't be registered as one.
//!
//! A compound expression crosses the worker codec as its function's name and
//! its overload's position, which the reading side resolves against the
//! [`Functions`] in the reader's context (`mln_wire::Context`).

pub(crate) mod builtin;

#[cfg(not(target_arch = "wasm32"))]
use std::borrow::Cow;
use std::sync::Arc;

pub use self::builtin::register_builtin_functions;
#[cfg(not(target_arch = "wasm32"))]
use crate::color::Color;
#[cfg(not(target_arch = "wasm32"))]
use crate::expression::EvalResult;
use crate::expression::parse::is_special_form;
use crate::expression::type_::Type;
use crate::expression::{Dependency, EvaluationContext, EvaluationResult, Expr};
#[cfg(not(target_family = "wasm"))]
use crate::hash::HashMap;

/// The parameter list of an overload: fixed types, or any number of
/// arguments of one type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Params {
    Fixed(Vec<Type>),
    Varargs(Type),
}

impl Params {
    /// Whether some number of arguments fits both.
    fn overlaps(&self, other: &Params) -> bool {
        match (self, other) {
            (Params::Fixed(a), Params::Fixed(b)) => a.len() == b.len(),
            _ => true,
        }
    }
}

/// What the built-in static analyses may assume about a function. `Plain`
/// for all but six built-ins. Only one function may claim `Zoom` and only
/// one `GlobalState` ([`Functions::add`] rejects a second).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Role {
    Plain,
    /// Reads the feature property whose key is the literal first argument
    /// (`get`, `has`).
    FeatureProperty,
    /// Reads the feature's id (`id`).
    FeatureId,
    /// Reads the feature's geometry type (`geometry-type`).
    GeometryType,
    /// The zoom level that a top-level `step` or `interpolate` may take as
    /// its input (`zoom`).
    Zoom,
    /// Reads the feature's state property whose key is the literal first
    /// argument (`feature-state`).
    FeatureState,
    /// Reads the global-state property whose key is the literal first
    /// argument (`global-state`).
    GlobalState,
}

/// Stateful evaluator for a dynamically registered expression function
/// overload.
///
/// Implementations are called synchronously from any thread (including parse
/// threads during constant folding, render threads, and tile worker threads)
/// and must be thread-safe.
pub trait DynamicEvaluator: Send + Sync + std::fmt::Debug {
    fn evaluate(&self, args: &[Expr], cx: &EvaluationContext<'_>) -> EvaluationResult;
}

/// An overload's evaluator, typed by its result so that a number, boolean,
/// string or color evaluates without a [`Value`](crate::expression::Value) in
/// between. `Value` is for every other built-in result type, and `Dynamic` is
/// for stateful external functions.
#[derive(Clone, Debug)]
pub enum Eval {
    #[cfg(not(target_arch = "wasm32"))]
    Number(fn(&[Expr], &EvaluationContext<'_>) -> EvalResult<f64>),
    #[cfg(not(target_arch = "wasm32"))]
    Boolean(fn(&[Expr], &EvaluationContext<'_>) -> EvalResult<bool>),
    #[cfg(not(target_arch = "wasm32"))]
    String(for<'e> fn(&'e [Expr], &EvaluationContext<'_>) -> EvalResult<Cow<'e, str>>),
    #[cfg(not(target_arch = "wasm32"))]
    Color(fn(&[Expr], &EvaluationContext<'_>) -> EvalResult<Color>),
    #[cfg(not(target_arch = "wasm32"))]
    Value(fn(&[Expr], &EvaluationContext<'_>) -> EvaluationResult),
    #[cfg(target_arch = "wasm32")]
    Builtin(builtin::BuiltinOp),
    Dynamic(Arc<dyn DynamicEvaluator>),
}

impl Eval {
    fn matches(&self, result: &Type) -> bool {
        match self {
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Number(_) => *result == Type::Number,
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Boolean(_) => *result == Type::Boolean,
            #[cfg(not(target_arch = "wasm32"))]
            Eval::String(_) => *result == Type::String,
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Color(_) => *result == Type::Color,
            #[cfg(not(target_arch = "wasm32"))]
            Eval::Value(_) => !matches!(result, Type::Number | Type::Boolean | Type::String | Type::Color),
            #[cfg(target_arch = "wasm32")]
            Eval::Builtin(_) => true,
            Eval::Dynamic(_) => !matches!(result, Type::Collator | Type::Error),
        }
    }
}

/// An overload as internal built-in registration takes it.
#[derive(Clone, Debug)]
pub(crate) struct OverloadSpec {
    pub(crate) result: Type,
    pub(crate) params: Params,
    pub(crate) dependencies: Dependency,
    pub(crate) role: Role,
    pub(crate) eval: Eval,
}

/// One overload of a dynamically registered expression function.
#[derive(Clone, Debug)]
pub struct DynamicOverload {
    pub result: Type,
    pub params: Params,
    pub dependencies: Dependency,
    pub eval: Arc<dyn DynamicEvaluator>,
}

#[derive(Debug)]
pub struct Overload {
    pub(crate) name: Arc<str>,
    /// The overload's position among its name's.
    pub(crate) index: u8,
    pub result: Type,
    pub params: Params,
    pub dependencies: Dependency,
    pub(crate) role: Role,
    pub eval: Eval,
}

impl Overload {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }
}

/// A function: its name and its overloads, in the order parsing tries them.
#[derive(Clone, Debug)]
pub struct FunctionDef {
    name: Arc<str>,
    overloads: Box<[Arc<Overload>]>,
}

impl FunctionDef {
    #[must_use]
    pub fn name(&self) -> &str {
        &self.name
    }

    #[must_use]
    pub fn overloads(&self) -> &[Arc<Overload>] {
        &self.overloads
    }
}

/// Why a registration was refused: a function by [`Functions::add_dynamic`], or a
/// layer type, a source type, an extension member or a projection by the
/// runtime's registry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegisterError {
    Duplicate(String),
    SpecialForm(String),
    OverloadCount(String),
    AmbiguousArity(String),
    EvalMismatch(String),
    RoleTaken(String),
    ProjectionName(String),
    InvalidProjection(String, String),
    EmptyFunctionName,
    InvalidDependencies(String, Dependency),
}

impl std::fmt::Display for RegisterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(target_family = "wasm")]
        {
            let _ = self;
            f.write_str("registration error")
        }
        #[cfg(not(target_family = "wasm"))]
        match self {
            Self::Duplicate(n) => write!(f, "\"{n}\" is already registered"),
            Self::SpecialForm(n) => write!(f, "\"{n}\" is an expression form, not a function"),
            Self::OverloadCount(n) => write!(f, "\"{n}\" needs between 1 and 256 overloads"),
            Self::AmbiguousArity(n) => write!(f, "two overloads of \"{n}\" take the same number of arguments"),
            Self::EvalMismatch(n) => write!(f, "an overload of \"{n}\" evaluates to another type than its result"),
            Self::RoleTaken(n) => write!(f, "\"{n}\" claims a role that another function has"),
            Self::ProjectionName(n) => write!(
                f,
                "the projection name \"{n}\" must be non-empty, at most 127 bytes, free of NUL bytes, and contain a \
                 colon or dot (such as \"EPSG:2193\" or \"org.maplibre.planar\")"
            ),
            Self::InvalidProjection(n, err) => write!(f, "the projection \"{n}\" is invalid: {err}"),
            Self::EmptyFunctionName => f.write_str("expression function name must not be empty"),
            Self::InvalidDependencies(n, deps) => {
                write!(f, "an overload of \"{n}\" declares unsupported dependencies ({deps})")
            }
        }
    }
}

impl std::error::Error for RegisterError {}

/// The expression functions that parsing resolves names against.
#[derive(Clone, Debug, Default)]
pub struct Functions {
    defs: Vec<FunctionDef>,
    #[cfg(not(target_family = "wasm"))]
    by_name: HashMap<Arc<str>, usize>,
}

impl Functions {
    /// No functions.
    #[must_use]
    pub fn new() -> Self {
        Functions::default()
    }

    /// The style specification's functions. Every call returns the same
    /// value, built on the first: it never changes, so sharing it is a cache.
    #[must_use]
    pub fn with_builtins() -> Arc<Functions> {
        static BUILTINS: crate::once::OnceCell<Arc<Functions>> = crate::once::OnceCell::new();
        Arc::clone(BUILTINS.get_or_init(|| {
            let mut functions = Functions::new();
            // Into no functions, the built-ins register: no two share a name
            // or a role, and none is an expression form.
            let registered = register_builtin_functions(&mut functions);
            debug_assert_eq!(registered, Ok(()));
            Arc::new(functions)
        }))
    }

    fn validate_header(&self, name: &str, count: usize) -> Result<(), RegisterError> {
        if name.is_empty() {
            return Err(RegisterError::EmptyFunctionName);
        }
        if is_special_form(name) {
            return Err(RegisterError::SpecialForm(name.to_owned()));
        }
        if self.contains(name) {
            return Err(RegisterError::Duplicate(name.to_owned()));
        }
        if count == 0 || count > usize::from(u8::MAX) + 1 {
            return Err(RegisterError::OverloadCount(name.to_owned()));
        }
        Ok(())
    }

    /// Checks whether a dynamically registered function `name` with `overloads`
    /// would be accepted by [`add_dynamic`](Self::add_dynamic) without mutating
    /// this registry.
    pub fn validate_dynamic(&self, name: &str, overloads: &[DynamicOverload]) -> Result<(), RegisterError> {
        self.validate_header(name, overloads.len())?;
        for (i, a) in overloads.iter().enumerate() {
            if !a.dependencies.is_subset_of(Dependency::DYNAMIC_CAPABILITIES) {
                return Err(RegisterError::InvalidDependencies(name.to_owned(), a.dependencies));
            }
            if overloads[..i].iter().any(|b| a.params.overlaps(&b.params)) {
                return Err(RegisterError::AmbiguousArity(name.to_owned()));
            }
            if matches!(a.result, Type::Collator | Type::Error) {
                return Err(RegisterError::EvalMismatch(name.to_owned()));
            }
        }
        Ok(())
    }

    /// Adds a dynamically registered function `name` with its overloads, in
    /// the order parsing tries them.
    ///
    /// Fails for an empty name, a name that is taken or is an expression form,
    /// an invalid overload count (not in 1..=256), overlapping arities, an
    /// unsupported result type (`Collator` or `Error`), or dependencies outside
    /// [`Dependency::DYNAMIC_CAPABILITIES`].
    pub fn add_dynamic(&mut self, name: &str, overloads: Vec<DynamicOverload>) -> Result<(), RegisterError> {
        self.validate_dynamic(name, &overloads)?;
        let mut specs = Vec::with_capacity(overloads.len());
        for o in overloads {
            specs.push(OverloadSpec {
                result: o.result,
                params: o.params,
                dependencies: o.dependencies,
                role: Role::Plain,
                eval: Eval::Dynamic(o.eval),
            });
        }
        self.add(name, specs)
    }

    /// Adds the function `name` with its overloads, in the order parsing
    /// tries them. Fails for a name that is taken or is an expression form,
    /// two overloads that take the same number of arguments, an evaluator of
    /// another type than its overload's result, or a role that only one
    /// function may have and another has.
    pub(crate) fn add(&mut self, name: &str, overloads: Vec<OverloadSpec>) -> Result<(), RegisterError> {
        self.validate_header(name, overloads.len())?;
        // Parsing parses the arguments for the one overload that takes as many
        // as it finds, so two of one arity would leave the second unreachable.
        for (i, a) in overloads.iter().enumerate() {
            if overloads[..i].iter().any(|b| a.params.overlaps(&b.params)) {
                return Err(RegisterError::AmbiguousArity(name.to_owned()));
            }
            if !a.eval.matches(&a.result) {
                return Err(RegisterError::EvalMismatch(name.to_owned()));
            }
        }
        for role in [Role::Zoom, Role::GlobalState] {
            let claims = |def: &FunctionDef| def.overloads.iter().any(|overload| overload.role == role);
            if overloads.iter().any(|overload| overload.role == role) && self.defs.iter().any(claims) {
                return Err(RegisterError::RoleTaken(name.to_owned()));
            }
        }
        let name: Arc<str> = Arc::from(name);
        let mut built = Vec::with_capacity(overloads.len());
        for (index, spec) in overloads.into_iter().enumerate() {
            built.push(Arc::new(Overload {
                name: Arc::clone(&name),
                index: index as u8,
                result: spec.result,
                params: spec.params,
                dependencies: spec.dependencies,
                role: spec.role,
                eval: spec.eval,
            }));
        }
        let overloads = built.into_boxed_slice();
        #[cfg(not(target_family = "wasm"))]
        self.by_name.insert(Arc::clone(&name), self.defs.len());
        self.defs.push(FunctionDef { name, overloads });
        Ok(())
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&FunctionDef> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.by_name.get(name).map(|&index| &self.defs[index])
        }
        #[cfg(target_family = "wasm")]
        {
            self.defs.iter().find(|def| def.name.as_ref() == name)
        }
    }

    #[must_use]
    pub fn contains(&self, name: &str) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            self.by_name.contains_key(name)
        }
        #[cfg(target_family = "wasm")]
        {
            self.get(name).is_some()
        }
    }

    /// Names of all registered functions, in registration order.
    pub fn names(&self) -> impl Iterator<Item = &str> + '_ {
        self.defs.iter().map(|def| def.name.as_ref())
    }
}

/// A context in which reading an [`Expr`] from the worker codec resolves
/// expressions against these functions.
impl mln_wire::Context for &Functions {
    fn provide<'a>(&'a mut self, request: &mut mln_wire::Request<'a>) {
        request.give::<Functions>(self);
    }
}

#[cfg(test)]
mod tests;
