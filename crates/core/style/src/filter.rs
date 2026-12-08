use std::hash::Hasher;
use std::sync::Arc;

use crate::conversion::{Convertible, Error};
use crate::expression::{
    Dependency, EvaluationContext, Expr, Functions, ParsingContext, Type, Value as ExpressionValue,
    feature_property_keys,
};
use crate::feature::Value;
use crate::once::OnceCell;
use crate::property::function::{conversion_errors, get, literal, matchable, number, op_vec, op0, op1, op2, owned};

#[derive(Clone, Debug, Default)]
pub struct Filter {
    pub expression: Option<Arc<Expr>>,
    legacy_filter: Option<Value>,
    /// [`Filter::property_keys`], found on first use.
    property_keys: OnceCell<Option<Box<[String]>>>,
    /// [`Filter::expression_hash`], found on first use.
    expression_hash: OnceCell<u64>,
    /// The hash of [`Filter::equality`]'s operand, found on first use.
    operand_hash: OnceCell<Option<u64>>,
    /// [`Filter::tile_filter`] and [`Filter::camera_expression`] of a filter
    /// that reads the camera, found on first use.
    camera_split: OnceCell<Option<Box<CameraSplit>>>,
}

/// A filter that reads the camera, as tiles and placement evaluate it.
#[derive(Clone, Debug)]
struct CameraSplit {
    tile: Filter,
    camera: Arc<Expr>,
}

/// A filter that holds where an operand equals a literal
/// ([`Filter::equality`]).
pub struct Equality<'a> {
    pub operand: &'a Expr,
    pub value: &'a ExpressionValue,
    /// A hash of the operand's structure, alike for equal operands.
    pub operand_hash: u64,
}

impl Filter {
    #[must_use]
    pub fn new(expression: Option<Arc<Expr>>, legacy_filter: Option<Value>) -> Self {
        Filter {
            expression,
            legacy_filter,
            property_keys: OnceCell::new(),
            expression_hash: OnceCell::new(),
            operand_hash: OnceCell::new(),
            camera_split: OnceCell::new(),
        }
    }

    pub(crate) fn is_set(&self) -> bool {
        self.expression.is_some() || self.legacy_filter.is_some()
    }

    pub fn evaluate(&self, context: &EvaluationContext<'_>) -> bool {
        let Some(expression) = &self.expression else {
            return true;
        };

        expression.eval_bool(context).unwrap_or(false)
    }

    /// Whether the filter reads the camera, as only a symbol layer's can:
    /// its tiles lay out with [`tile_filter`](Self::tile_filter), and
    /// placement evaluates [`camera_expression`](Self::camera_expression)
    /// for each symbol.
    #[must_use]
    pub fn reads_camera(&self) -> bool {
        self.expression.as_ref().is_some_and(|expression| expression.has(Dependency::CAMERA))
    }

    /// What a tile's layout evaluates of the filter: all of it, unless it
    /// reads the camera. Then it is the operands of a top-level `all` that
    /// don't, or nothing, which selects every feature.
    #[must_use]
    pub fn tile_filter(&self) -> &Filter {
        self.camera_split().map_or(self, |split| &split.tile)
    }

    /// What placement evaluates of a filter that reads the camera: the
    /// operands of a top-level `all` that do, or all of it. A feature passes
    /// the filter where it passes both this and
    /// [`tile_filter`](Self::tile_filter). `None` for a filter that doesn't
    /// read the camera.
    #[must_use]
    pub fn camera_expression(&self) -> Option<&Arc<Expr>> {
        self.camera_split().map(|split| &split.camera)
    }

    fn camera_split(&self) -> Option<&CameraSplit> {
        let split = self.camera_split.get_or_init(|| {
            let expression = self.expression.as_ref().filter(|expression| expression.has(Dependency::CAMERA))?;
            let Some(operands) = expression.as_all() else {
                return Some(Box::new(CameraSplit { tile: Filter::default(), camera: Arc::clone(expression) }));
            };
            // `all` evaluates its operands in order, and fails, or is false,
            // where one is: in any order, as here, it is the same.
            let mut camera = Vec::new();
            let mut tile = Vec::new();
            for operand in operands {
                if operand.has(Dependency::CAMERA) {
                    camera.push(operand.clone());
                } else {
                    tile.push(operand.clone());
                }
            }
            let conjunction = |mut operands: Vec<Expr>| match operands.len() {
                1 => operands.pop(),
                _ => Some(Expr::all(operands)),
            };
            let tile = if tile.is_empty() { None } else { conjunction(tile).map(Arc::new) };
            let camera = conjunction(camera).map_or_else(|| Arc::clone(expression), Arc::new);
            Some(Box::new(CameraSplit { tile: Filter::new(tile, None), camera }))
        });
        split.as_deref()
    }

    /// The property keys the filter reads, sorted, if they and
    /// the geometry type are all it reads of a feature
    /// ([`feature_property_keys`]). The filter then selects features with
    /// the same geometry type and the same values under those keys alike.
    /// `None` without an expression.
    pub fn property_keys(&self) -> Option<&[String]> {
        let keys = self.property_keys.get_or_init(|| {
            let expression = self.expression.as_ref()?;
            feature_property_keys(expression).map(Vec::into_boxed_slice)
        });
        keys.as_deref()
    }

    /// A hash of the expression's structure
    /// ([`Expr::hash_structure`]), so that filters whose expressions
    /// are equal hash alike, whether or not they share them.
    pub fn expression_hash(&self) -> u64 {
        *self.expression_hash.get_or_init(|| {
            #[cfg(not(target_family = "wasm"))]
            let mut state = std::hash::DefaultHasher::new();
            #[cfg(target_family = "wasm")]
            let mut state = std::hash::BuildHasher::build_hasher(&crate::hash::RandomState::default());
            if let Some(expression) = &self.expression {
                expression.hash_structure(&mut state);
            }
            state.finish()
        })
    }

    /// The operand and literal of a filter `["==", operand,
    /// literal]`, which selects the features whose operand evaluates to a
    /// value equal to the literal. Filters over one source layer that
    /// compare the same operand can then share its value for each feature.
    pub fn equality(&self) -> Option<Equality<'_>> {
        let (operand, value) = self.expression.as_ref()?.as_equality()?;
        let operand_hash = (*self.operand_hash.get_or_init(|| {
            #[cfg(not(target_family = "wasm"))]
            let mut state = std::hash::DefaultHasher::new();
            #[cfg(target_family = "wasm")]
            let mut state = std::hash::BuildHasher::build_hasher(&crate::hash::RandomState::default());
            operand.hash_structure(&mut state);
            Some(state.finish())
        }))?;
        Some(Equality { operand, value, operand_hash })
    }

    pub(crate) fn serialize(&self) -> Value {
        if let Some(legacy_filter) = &self.legacy_filter {
            legacy_filter.clone()
        } else if let Some(expression) = &self.expression {
            Expr::serialize(expression)
        } else {
            Value::Null
        }
    }
}

impl PartialEq for Filter {
    /// Two filters are equal when their expressions are, whether or not
    /// they share them.
    fn eq(&self, other: &Self) -> bool {
        match (&self.expression, &other.expression) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b) || **a == **b,
            (None, None) => true,
            _ => false,
        }
    }
}

/// Converts a filter: an expression, which parses against `functions`, or a
/// legacy filter, which becomes the expression it stands for. It may not
/// read the camera.
pub fn convert_filter(value: &Convertible<'_>, functions: &Arc<Functions>, error: &mut Error) -> Option<Filter> {
    convert_filter_reading_camera(value, functions, false, error)
}

/// Converts a filter as [`convert_filter`] does, which may read the camera
/// where `reads_camera`, as a symbol layer's may
/// ([`Filter::reads_camera`]).
pub fn convert_filter_reading_camera(
    value: &Convertible<'_>,
    functions: &Arc<Functions>,
    reads_camera: bool,
    error: &mut Error,
) -> Option<Filter> {
    let legacy = if is_expression(value) { None } else { Some(legacy_filter_expression(value, error)?) };
    let mut parsing_context = ParsingContext::with_expected(functions, Type::Boolean);
    let parsed = match &legacy {
        Some(legacy) => parsing_context.parse_expression(&Convertible::from(legacy), None),
        None => parsing_context.parse_expression(value, None),
    };
    let Some(parsed) = parsed else {
        error.set(if legacy.is_some() {
            conversion_errors(&parsing_context)
        } else {
            parsing_context.combined_errors()
        });
        return None;
    };
    if !reads_camera && parsed.has(Dependency::CAMERA) {
        error.set(crate::error::diag_str!(
            "invalid filter",
            "camera expressions are only supported in symbol layer filters"
        ));
        return None;
    }
    let legacy_filter = legacy.is_some().then(|| owned(value)).filter(|_| !value.is_undefined());
    Some(Filter::new(Some(Arc::new(parsed)), legacy_filter))
}

/// Which of the two filter syntaxes a filter belongs to, as the style
/// specification classifies them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Syntax {
    /// Valid only as an expression, such as `["==", ["get", "x"], 1]`.
    Expression,
    /// Valid only as a legacy filter, such as `["!in", "x", 1]`.
    Legacy,
    /// Valid as both with the same meaning, such as `true` or
    /// `["has", "x"]`, so no evidence of either.
    Neutral,
}

fn is_expression(filter: &Convertible<'_>) -> bool {
    classify(filter) != Syntax::Legacy
}

fn classify(filter: &Convertible<'_>) -> Syntax {
    if filter.to_bool().is_some() {
        return Syntax::Neutral;
    }
    if !filter.is_array() || filter.array_length() == 0 {
        return Syntax::Legacy;
    }
    let Some(op) = filter.array_member(0).to_string() else {
        return Syntax::Expression;
    };
    let expression_if = |is_expression: bool| if is_expression { Syntax::Expression } else { Syntax::Legacy };
    match op.as_str() {
        "has" => match filter.array_member(1).to_string().as_deref() {
            _ if filter.array_length() < 2 => Syntax::Legacy,
            Some("$id" | "$type") => Syntax::Legacy,
            _ if filter.array_length() == 2 => Syntax::Neutral,
            _ => Syntax::Expression,
        },
        // Legacy `in` tests a property against a set of values, the `in`
        // expression for a substring, so the scalar form stays legacy.
        "in" => expression_if(
            filter.array_length() >= 3
                && (filter.array_member(1).to_string().is_none() || filter.array_member(2).is_array()),
        ),
        "!in" | "!has" | "none" => Syntax::Legacy,
        "==" | "!=" | ">" | ">=" | "<" | "<=" => expression_if(
            filter.array_length() != 3 || filter.array_member(1).is_array() || filter.array_member(2).is_array(),
        ),
        // One expression child makes the whole tree an expression.
        "any" | "all" => {
            let mut syntax = Syntax::Neutral;
            for i in 1..filter.array_length() {
                match classify(&filter.array_member(i)) {
                    Syntax::Expression => return Syntax::Expression,
                    Syntax::Legacy => syntax = Syntax::Legacy,
                    Syntax::Neutral => {}
                }
            }
            syntax
        }
        _ => Syntax::Expression,
    }
}

#[cold]
#[inline(never)]
fn fail_msg(error: &mut Error, message: &str) -> Option<Value> {
    error.set(message);
    None
}

macro_rules! fail {
    ($error:expr, $message:literal) => {
        fail_msg($error, crate::error::diag_str!("invalid filter", $message))
    };
}

/// What a legacy filter compares: the feature's geometry type, its id or
/// one of its properties.
fn operand(property: &str) -> Value {
    match property {
        "$type" => op0("geometry-type"),
        "$id" => op0("id"),
        key => get(key),
    }
}

/// Whether the feature's `property` equals `value`. A property equals null
/// only where the feature has it.
fn equals(property: &str, value: Value) -> Value {
    if value == Value::Null && property != "$id" && property != "$type" {
        return op2("all", op1("has", property.into()), op2("==", get(property), Value::Null));
    }
    op2("==", operand(property), literal(value))
}

/// `["==", key, value]` and the other comparisons. An ordering holds only
/// between two numbers or two strings, where an expression would fail.
fn comparison(name: &str, filter: &Convertible<'_>, error: &mut Error) -> Option<Value> {
    let Some(property) = filter.array_member(1).to_string() else {
        return fail!(error, "filter property must be a string");
    };
    if filter.array_length() != 3 {
        return fail!(error, "filter must compare a property with one value");
    }
    let value = owned(&filter.array_member(2));
    match name {
        "==" => Some(equals(&property, value)),
        "!=" => Some(op1("!", equals(&property, value))),
        _ if property == "$type" => fail!(error, "a geometry type can only be compared for equality"),
        _ => {
            let ty = match value {
                Value::String(_) => "string",
                _ if number(&value).is_some() => "number",
                _ => return Some(false.into()),
            };
            let operand = operand(&property);
            let is_type = op2("==", op1("typeof", operand.clone()), ty.into());
            Some(op_vec("case", vec![is_type, op2(name, operand, value), false.into()]))
        }
    }
}

fn has(filter: &Convertible<'_>, error: &mut Error) -> Option<Value> {
    match filter.array_member(1).to_string().as_deref() {
        None => fail!(error, "filter property must be a string"),
        Some("$type") => Some(true.into()),
        Some("$id") => Some(op2("!=", op0("id"), Value::Null)),
        Some(key) => Some(op1("has", key.into())),
    }
}

fn in_(filter: &Convertible<'_>, error: &mut Error) -> Option<Value> {
    let Some(property) = filter.array_member(1).to_string() else {
        return fail!(error, "filter property must be a string");
    };
    let mut values: Vec<Value> = Vec::new();
    for i in 2..filter.array_length() {
        let value = owned(&filter.array_member(i));
        let value = number(&value).map_or(value, Value::Double);
        if !values.contains(&value) {
            values.push(value);
        }
    }
    if values.is_empty() {
        return Some(false.into());
    }
    if matchable(&values) {
        return Some(op_vec("match", vec![operand(&property), Value::Array(values), true.into(), false.into()]));
    }
    let mut eqs = Vec::with_capacity(values.len());
    for value in values {
        eqs.push(equals(&property, value));
    }
    Some(op_vec("any", eqs))
}

/// A legacy filter, as the expression the style specification defines it
/// by.
fn legacy_filter_expression(filter: &Convertible<'_>, error: &mut Error) -> Option<Value> {
    if filter.is_undefined() {
        return Some(true.into());
    }
    // A boolean means itself in either syntax.
    if let Some(value) = filter.to_bool() {
        return Some(value.into());
    }
    if !filter.is_array() || filter.array_length() == 0 {
        return fail!(error, "filter value must be a non empty array");
    }
    let Some(name) = filter.array_member(0).to_string() else {
        return fail!(error, "filter operator must be a string");
    };
    if filter.array_length() <= 1 {
        return Some((name != "any").into());
    }
    let (negate, expr) = match name.as_str() {
        "within" => (false, owned(filter)),
        "==" | "!=" | "<" | ">" | "<=" | ">=" => (false, comparison(&name, filter, error)?),
        "any" | "all" | "none" => {
            let len = filter.array_length();
            let mut children = Vec::with_capacity(len - 1);
            for i in 1..len {
                children.push(legacy_filter_expression(&filter.array_member(i), error)?);
            }
            let op = if name == "all" { "all" } else { "any" };
            (name == "none", op_vec(op, children))
        }
        "in" | "!in" => (name.starts_with('!'), in_(filter, error)?),
        "has" | "!has" => (name.starts_with('!'), has(filter, error)?),
        _ => (false, true.into()),
    };
    Some(if negate { op1("!", expr) } else { expr })
}

#[cfg(test)]
#[path = "filter_test.rs"]
mod tests;
