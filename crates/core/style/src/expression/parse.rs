#[cfg(not(target_family = "wasm"))]
use std::fmt::Write as _;
use std::rc::Rc;
use std::sync::Arc;

use crate::collections::VecMap;
use crate::color::ColorSpace;
use crate::conversion::Convertible;
#[cfg(not(target_family = "wasm"))]
use crate::conversion::json_type;
use crate::expression::forms::assertion::Assertion;
use crate::expression::forms::at::At;
use crate::expression::forms::boolean_operator::{parse_all, parse_any};
use crate::expression::forms::case::Case;
use crate::expression::forms::coalesce::Coalesce;
use crate::expression::forms::coercion::Coercion;
use crate::expression::forms::collator::CollatorExpression;
use crate::expression::forms::comparison::{CmpOp, parse_comparison};
use crate::expression::forms::compound::parse_compound_expression;
use crate::expression::forms::distance::Distance;
use crate::expression::forms::format::FormatExpression;
use crate::expression::forms::image::ImageExpression;
use crate::expression::forms::in_::In;
use crate::expression::forms::index_of::IndexOf;
use crate::expression::forms::interpolate::parse_interpolate;
use crate::expression::forms::let_::{Let, Var};
use crate::expression::forms::literal::Literal;
use crate::expression::forms::match_::parse_match;
use crate::expression::forms::number_format::NumberFormat;
use crate::expression::forms::semiliteral::Semiliteral;
use crate::expression::forms::slice::Slice;
use crate::expression::forms::step::Step;
use crate::expression::forms::within::Within;
use crate::expression::functions::Functions;
use crate::expression::type_::Type;
#[cfg(not(target_family = "wasm"))]
use crate::expression::type_::check_subtype;
#[cfg(target_family = "wasm")]
use crate::expression::type_::is_subtype;
use crate::expression::value::Value;
use crate::expression::zoom_curve::find_zoom_curve;
use crate::expression::{Dependency, EvaluationContext, Expr, Node};

/// An expression parsing error. `Display` writes `key: message`, or the
/// message alone when the key is empty.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, Default, PartialEq, Eq, thiserror::Error)]
pub struct ParsingError {
    pub message: String,
    pub key: String,
}

#[cfg(target_family = "wasm")]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParsingError;

impl std::fmt::Display for ParsingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        #[cfg(not(target_family = "wasm"))]
        {
            if !self.key.is_empty() {
                write!(f, "{}: ", self.key)?;
            }
            f.write_str(&self.message)
        }
        #[cfg(target_family = "wasm")]
        {
            f.write_str("parse error")
        }
    }
}

#[cfg(target_family = "wasm")]
impl std::error::Error for ParsingError {}

pub type ParseResult = Option<Expr>;

/// The bindings of a `let` scope, by name.
pub(crate) type Bindings = VecMap<String, Arc<Expr>>;

pub(crate) struct Scope {
    bindings: Bindings,
    parent: Option<Rc<Scope>>,
}

impl Scope {
    #[must_use]
    pub(crate) fn new(bindings: Bindings, parent: Option<Rc<Scope>>) -> Self {
        Scope { bindings, parent }
    }

    #[must_use]
    pub(crate) fn get(&self, name: &str) -> Option<Arc<Expr>> {
        if let Some(binding) = self.bindings.get(name) {
            Some(Arc::clone(binding))
        } else if let Some(parent) = &self.parent {
            parent.get(name)
        } else {
            None
        }
    }
}

/// Controls the annotation behavior of the parser when encountering an
/// expression whose type is not a subtype of the expected type. The default
/// behavior, used when `Option<TypeAnnotationOption>` is `None`, is as
/// follows:
///
/// When we expect a number, string, boolean, or array but have a value, wrap
/// it in an assertion. When we expect a color or formatted string, but have a
/// string or value, wrap it in a coercion. Otherwise, we do static
/// type-checking.
///
/// These behaviors are overridable for:
///   * The "coalesce" operator, which needs to omit type annotations.
///   * String-valued properties (e.g. `text-field`), where coercion is more
///     convenient than assertion.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeAnnotationOption {
    Coerce,
    Assert,
    Omit,
}

/// The state of parsing one expression: the functions its names resolve
/// against, where in the expression it is, what type is expected there, the
/// `let` bindings in scope and the errors so far.
pub struct ParsingContext {
    #[cfg(not(target_family = "wasm"))]
    key: String,
    expected: Option<Type>,
    scope: Option<Rc<Scope>>,
    #[cfg(not(target_family = "wasm"))]
    errors: Vec<ParsingError>,
    #[cfg(target_family = "wasm")]
    has_error: bool,
    functions: Arc<Functions>,
}

/// What an expression can read while it evaluates that keeps it from folding
/// into a literal at parse time.
///
/// "is-supported-script" isn't among these, so `["is-supported-script",
/// "<literal>"]` folds into a constant without font faces. Left unfolded, a
/// feature-independent use in a layout property such as text-field isn't a
/// literal, and property conversion rejects it. Styles in practice pass a
/// feature property, which keeps the expression from folding anyway.
const EVALUATION_INPUTS: Dependency = Dependency(
    Dependency::FEATURE.0
        | Dependency::ZOOM.0
        | Dependency::ELEVATION.0
        | Dependency::GLOBAL_STATE.0
        | Dependency::PROPERTY_INPUT.0
        | Dependency::CAMERA.0
        | Dependency::HOST.0
        | Dependency::TILE.0,
);

fn is_constant(expression: &Expr) -> bool {
    match expression.node() {
        Node::Var(var) => return is_constant(var.bound_expression()),
        Node::Compound(compound) if compound.overload().result == Type::Error => return false,
        _ => {}
    }

    let is_type_annotation = matches!(expression.node(), Node::Coercion(_) | Node::Assertion(_));

    let mut children_constant = true;
    expression.each_child(&mut |child| {
        // We can _almost_ assume that if `expressions` children are constant,
        // they would already have been evaluated to literals when they
        // were parsed. Type annotations are the exception, because they might
        // have been inferred and added after a child was parsed.

        // So we recurse into `is_constant` for the children of type
        // annotations, but otherwise simply check whether they are literals.
        if is_type_annotation {
            children_constant = children_constant && is_constant(child);
        } else {
            children_constant = children_constant && child.literal_value().is_some();
        }
    });

    children_constant && !expression.has(EVALUATION_INPUTS)
}

macro_rules! special_forms_table {
    ($(($name:literal, $variant:ident)),* $(,)?) => {
        #[repr(u8)]
        #[derive(Clone, Copy)]
        enum SpecialForm {
            $($variant,)*
        }

        #[cfg(target_family = "wasm")]
        const SPECIAL_FORM_NAMES: &str = concat!($($name, "\0",)*);
        #[cfg(target_family = "wasm")]
        const SPECIAL_FORMS: &[SpecialForm] = &[$(SpecialForm::$variant,)*];

        /// The expression form named by `name`, if it isn't a compound expression.
        fn special_form(name: &str) -> Option<SpecialForm> {
            #[cfg(target_family = "wasm")]
            {
                let i = SPECIAL_FORM_NAMES.split_terminator('\0').position(|n| n == name)?;
                SPECIAL_FORMS.get(i).copied()
            }
            #[cfg(not(target_family = "wasm"))]
            {
                match name {
                    $($name => Some(SpecialForm::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

special_forms_table![
    ("==", Eq),
    ("!=", Ne),
    (">", Gt),
    ("<", Lt),
    (">=", Ge),
    ("<=", Le),
    ("all", All),
    ("any", Any),
    ("array", AssertArray),
    ("boolean", AssertBool),
    ("number", AssertNum),
    ("object", AssertObj),
    ("string", AssertStr),
    ("at", At),
    ("in", In),
    ("case", Case),
    ("coalesce", Coalesce),
    ("collator", Collator),
    ("distance", Distance),
    ("format", Format),
    ("image", Image),
    ("interpolate", InterpRgb),
    ("interpolate-hcl", InterpHcl),
    ("interpolate-lab", InterpLab),
    ("interpolate-oklch", InterpOklch),
    ("interpolate-oklab", InterpOklab),
    ("length", Length),
    ("let", Let),
    ("literal", Literal),
    ("match", Match),
    ("number-format", NumberFormat),
    ("step", Step),
    ("to-boolean", ToBool),
    ("to-color", ToColor),
    ("to-padding", ToPadding),
    ("to-number", ToNum),
    ("to-string", ToStr),
    ("var", Var),
    ("within", Within),
    ("index-of", IndexOf),
    ("slice", Slice),
    ("semiliteral", Semiliteral),
];

/// Whether `name` is an expression form, which parses its own arguments,
/// rather than a function.
#[must_use]
pub(crate) fn is_special_form(name: &str) -> bool {
    special_form(name).is_some()
}

impl ParsingContext {
    #[must_use]
    pub fn new(functions: &Arc<Functions>) -> Self {
        ParsingContext {
            #[cfg(not(target_family = "wasm"))]
            key: String::new(),
            expected: None,
            scope: None,
            #[cfg(not(target_family = "wasm"))]
            errors: Vec::new(),
            #[cfg(target_family = "wasm")]
            has_error: false,
            functions: Arc::clone(functions),
        }
    }

    #[must_use]
    pub fn with_expected(functions: &Arc<Functions>, expected: Type) -> Self {
        ParsingContext { expected: Some(expected), ..ParsingContext::new(functions) }
    }

    /// A context that resolves no function names, for parsing values that
    /// have none, such as GeoJSON.
    pub(crate) fn without_functions() -> Self {
        ParsingContext::new(&Arc::new(Functions::new()))
    }

    /// A context at this one's key, with its functions and errors of its own.
    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn detached(&self) -> Self {
        ParsingContext { key: self.key.clone(), ..ParsingContext::new(&self.functions) }
    }

    /// Parse `value` as the `index`th operand, temporarily switching `key`,
    /// `expected`, and `scope` while sharing `self.errors`.
    fn parse_child(
        &mut self,
        value: &Convertible<'_>,
        index: usize,
        expected: Option<Type>,
        scope: Option<Rc<Scope>>,
        type_annotation_option: Option<TypeAnnotationOption>,
    ) -> ParseResult {
        #[cfg(not(target_family = "wasm"))]
        let prev_key_len = {
            let len = self.key.len();
            let _ = write!(self.key, "[{index}]");
            len
        };
        #[cfg(target_family = "wasm")]
        let _ = index;
        let prev_expected = std::mem::replace(&mut self.expected, expected);
        let prev_scope = std::mem::replace(&mut self.scope, scope);
        let result = self.parse_value(value, type_annotation_option);
        #[cfg(not(target_family = "wasm"))]
        self.key.truncate(prev_key_len);
        self.expected = prev_expected;
        self.scope = prev_scope;
        result
    }

    pub(crate) fn functions(&self) -> &Arc<Functions> {
        &self.functions
    }

    #[must_use]
    pub(crate) fn expected(&self) -> Option<Type> {
        self.expected.clone()
    }

    #[must_use]
    pub(crate) fn expected_non_value(&self) -> Option<Type> {
        self.expected.as_ref().filter(|t| **t != Type::Value).cloned()
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn parse_args(&mut self, value: &Convertible<'_>, start: usize, expected: &Type) -> Option<Vec<Expr>> {
        let length = value.array_length();
        let mut parsed = Vec::with_capacity(length.saturating_sub(start));
        for i in start..length {
            parsed.push(self.parse(&value.array_member(i), i, Some(expected.clone()), None)?);
        }
        Some(parsed)
    }

    #[must_use]
    pub fn errors(&self) -> Vec<ParsingError> {
        #[cfg(not(target_family = "wasm"))]
        {
            self.errors.clone()
        }
        #[cfg(target_family = "wasm")]
        {
            if self.has_error { vec![ParsingError] } else { Vec::new() }
        }
    }

    #[must_use]
    pub(crate) fn has_errors(&self) -> bool {
        #[cfg(not(target_family = "wasm"))]
        {
            !self.errors.is_empty()
        }
        #[cfg(target_family = "wasm")]
        {
            self.has_error
        }
    }

    #[must_use]
    pub fn combined_errors(&self) -> String {
        #[cfg(not(target_family = "wasm"))]
        {
            self.errors.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n")
        }
        #[cfg(target_family = "wasm")]
        {
            if self.has_error { String::from("parse error") } else { String::new() }
        }
    }

    /// Parse the given style-spec JSON value as an expression.
    pub fn parse_expression(
        &mut self,
        value: &Convertible<'_>,
        type_annotation_option: Option<TypeAnnotationOption>,
    ) -> ParseResult {
        self.parse_value(value, type_annotation_option)
    }

    /// Parse the given style-spec JSON value as an expression intended to be
    /// used in a layout or paint property. This entails checking additional
    /// constraints that exist in that context but not, e.g., for filters.
    pub fn parse_layer_property_expression(&mut self, value: &Convertible<'_>) -> ParseResult {
        let type_annotation_option =
            if self.expected.as_ref() == Some(&Type::String) { Some(TypeAnnotationOption::Coerce) } else { None };
        let parsed = self.parse_value(value, type_annotation_option);

        // If the expression is zoom-dependent, validate that we can resolve a
        // zoom curve or treat it as an error
        if let Some(p) = &parsed
            && p.has(Dependency::ZOOM)
        {
            match find_zoom_curve(p) {
                Err(err) => {
                    #[cfg(not(target_family = "wasm"))]
                    self.error(err.message);
                    #[cfg(target_family = "wasm")]
                    {
                        let _ = err;
                        self.error_static();
                    }
                    return None;
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    self.error_str(crate::error::diag_str!(
                        "invalid zoom expression",
                        r#""zoom" expression may only be used as input to a top-level "step" or "interpolate" expression."#
                    ));
                    return None;
                }
            }
        }
        parsed
    }

    /// Parse a child expression. For use by the forms' parsers.
    pub(crate) fn parse(
        &mut self,
        value: &Convertible<'_>,
        index: usize,
        expected: Option<Type>,
        type_annotation_option: Option<TypeAnnotationOption>,
    ) -> ParseResult {
        let scope = self.scope.clone();
        self.parse_child(value, index, expected, scope, type_annotation_option)
    }

    /// Parse a child expression with additional bindings in scope.
    pub(crate) fn parse_with_bindings(
        &mut self,
        value: &Convertible<'_>,
        index: usize,
        expected: Option<Type>,
        bindings: &Bindings,
    ) -> ParseResult {
        let scope = Some(Rc::new(Scope::new(bindings.clone(), self.scope.clone())));
        self.parse_child(value, index, expected, scope, None)
    }

    /// Check whether `t` is a subtype of `expected`, collecting an error if
    /// not.
    pub(crate) fn check_type(&mut self, t: &Type) {
        let Some(expected) = &self.expected else {
            return;
        };
        #[cfg(target_family = "wasm")]
        if !is_subtype(expected, t) {
            self.error_static();
        }
        #[cfg(not(target_family = "wasm"))]
        if let Err(mismatch) = check_subtype(expected, t) {
            self.error(mismatch.to_string());
        }
    }

    /// Check whether `actual` is a subtype of `expected`, recording an error
    /// at `child` if not. Returns `true` when it is a subtype.
    pub(crate) fn check_subtype_at(&mut self, expected: &Type, actual: &Type, child: usize) -> bool {
        #[cfg(target_family = "wasm")]
        {
            let _ = child;
            if is_subtype(expected, actual) {
                true
            } else {
                self.error_static();
                false
            }
        }
        #[cfg(not(target_family = "wasm"))]
        match check_subtype(expected, actual) {
            Err(mismatch) => {
                self.error_at(mismatch.to_string(), child);
                false
            }
            Ok(()) => true,
        }
    }

    #[must_use]
    pub(crate) fn binding(&self, name: &str) -> Option<Arc<Expr>> {
        self.scope.as_ref()?.get(name)
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    fn error_static(&mut self) {
        self.has_error = true;
    }

    #[cfg_attr(target_family = "wasm", inline)]
    #[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
    #[cfg_attr(
        target_family = "wasm",
        expect(clippy::needless_pass_by_value, reason = "signature matches native ParsingContext::error")
    )]
    pub(crate) fn error(&mut self, message: impl Into<String>) {
        #[cfg(not(target_family = "wasm"))]
        self.errors.push(ParsingError { message: message.into(), key: self.key.clone() });
        #[cfg(target_family = "wasm")]
        {
            let _ = message;
            self.has_error = true;
        }
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_str(&mut self, _message: &str) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_str(&mut self, message: &str) {
        self.error(message.to_owned());
    }

    #[cfg_attr(target_family = "wasm", inline)]
    #[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
    pub(crate) fn error_at(&mut self, message: impl Into<String>, child: usize) {
        #[cfg(target_family = "wasm")]
        {
            let _ = (message, child);
            self.has_error = true;
        }
        #[cfg(not(target_family = "wasm"))]
        self.errors.push(ParsingError { message: message.into(), key: format!("{}[{}]", self.key, child) });
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_str_at(&mut self, _message: &str, _child: usize) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_str_at(&mut self, message: &str, child: usize) {
        self.error_at(message.to_owned(), child);
    }

    #[cfg_attr(target_family = "wasm", inline)]
    #[cfg_attr(not(target_family = "wasm"), cold, inline(never))]
    pub(crate) fn error_at2(&mut self, message: impl Into<String>, child: usize, grandchild: usize) {
        #[cfg(target_family = "wasm")]
        {
            let _ = (message, child, grandchild);
            self.has_error = true;
        }
        #[cfg(not(target_family = "wasm"))]
        self.errors
            .push(ParsingError { message: message.into(), key: format!("{}[{}][{}]", self.key, child, grandchild) });
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_str_at2(&mut self, _message: &str, _child: usize, _grandchild: usize) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_str_at2(&mut self, message: &str, child: usize, grandchild: usize) {
        self.error_at2(message.to_owned(), child, grandchild);
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_expected_args(&mut self, _expected: &str, _found: usize) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_expected_args(&mut self, expected: &str, found: usize) {
        self.error(format!("Expected {expected}, but found {found} instead."));
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_expected_at_least(&mut self, _min: usize, _found: usize) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_expected_at_least(&mut self, min: usize, found: usize) {
        self.error(format!("Expected at least {min} arguments, but found only {found}."));
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_expected_type(&mut self, _expected: &str, _found: &Type) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_expected_type(&mut self, expected: &str, found: &Type) {
        self.error(format!(
            "Expected argument of type {expected}, but found {} instead.",
            crate::expression::type_::to_string(found)
        ));
    }

    #[cfg(target_family = "wasm")]
    #[inline]
    pub(crate) fn error_expected_arg_type(&mut self, _ordinal: &str, _expected: &str, _found: &Type, _dot: bool) {
        self.error_static();
    }

    #[cfg(not(target_family = "wasm"))]
    #[cold]
    #[inline(never)]
    pub(crate) fn error_expected_arg_type(&mut self, ordinal: &str, expected: &str, found: &Type, dot: bool) {
        self.error(format!(
            "Expected {ordinal} argument to be of type {expected}, but found {} instead{}",
            crate::expression::type_::to_string(found),
            if dot { "." } else { "" }
        ));
    }

    #[cfg(not(target_family = "wasm"))]
    pub(crate) fn append_errors(&mut self, ctx: &mut ParsingContext) {
        self.errors.append(&mut ctx.errors);
    }

    pub(crate) fn clear_errors(&mut self) {
        #[cfg(not(target_family = "wasm"))]
        self.errors.clear();
        #[cfg(target_family = "wasm")]
        {
            self.has_error = false;
        }
    }

    /// Parse the given style-spec JSON value as an expression: a literal, or
    /// the form or function that `value[0]` names.
    fn parse_value(
        &mut self,
        value: &Convertible<'_>,
        type_annotation_option: Option<TypeAnnotationOption>,
    ) -> ParseResult {
        let parsed = if value.is_array() {
            let length = value.array_length();
            if length == 0 {
                self.error_str(crate::error::diag_str!(
                    "invalid expression",
                    r#"Expected an array with at least one element. If you wanted a literal array, use ["literal", []]."#
                ));
                return None;
            }

            let Some(op) = value.array_member(0).to_string() else {
                self.error_at(
                    crate::error::diag!(
                        "invalid expression",
                        r#"Expression name must be a string, but found {} instead. If you wanted a literal array, use ["literal", [...]]."#,
                        json_type(&value.array_member(0))
                    ),
                    0,
                );
                return None;
            };

            match special_form(&op) {
                Some(
                    form @ (SpecialForm::Eq
                    | SpecialForm::Ne
                    | SpecialForm::Gt
                    | SpecialForm::Lt
                    | SpecialForm::Ge
                    | SpecialForm::Le),
                ) => {
                    let cmp_op = match form {
                        SpecialForm::Eq => CmpOp::Eq,
                        SpecialForm::Ne => CmpOp::Ne,
                        SpecialForm::Gt => CmpOp::Gt,
                        SpecialForm::Lt => CmpOp::Lt,
                        SpecialForm::Ge => CmpOp::Ge,
                        _ => CmpOp::Le,
                    };
                    parse_comparison(cmp_op, value, self)
                }
                Some(SpecialForm::All) => parse_all(value, self),
                Some(SpecialForm::Any) => parse_any(value, self),
                Some(
                    form @ (SpecialForm::AssertArray
                    | SpecialForm::AssertBool
                    | SpecialForm::AssertNum
                    | SpecialForm::AssertObj
                    | SpecialForm::AssertStr),
                ) => {
                    let ty = match form {
                        SpecialForm::AssertArray => None,
                        SpecialForm::AssertBool => Some(Type::Boolean),
                        SpecialForm::AssertNum => Some(Type::Number),
                        SpecialForm::AssertObj => Some(Type::Object),
                        _ => Some(Type::String),
                    };
                    Assertion::parse(ty, value, self)
                }
                Some(SpecialForm::At) => At::parse(value, self),
                Some(SpecialForm::In) => In::parse(value, self),
                Some(SpecialForm::Case) => Case::parse(value, self),
                Some(SpecialForm::Coalesce) => Coalesce::parse(value, self),
                Some(SpecialForm::Collator) => CollatorExpression::parse(value, self),
                Some(SpecialForm::Distance) => Distance::parse(value, self),
                Some(SpecialForm::Format) => FormatExpression::parse(value, self),
                Some(SpecialForm::Image) => ImageExpression::parse(value, self),
                Some(
                    form @ (SpecialForm::InterpRgb
                    | SpecialForm::InterpHcl
                    | SpecialForm::InterpLab
                    | SpecialForm::InterpOklch
                    | SpecialForm::InterpOklab),
                ) => {
                    let space = match form {
                        SpecialForm::InterpRgb => ColorSpace::Rgb,
                        SpecialForm::InterpHcl => ColorSpace::Hcl,
                        SpecialForm::InterpLab => ColorSpace::Lab,
                        SpecialForm::InterpOklch => ColorSpace::Oklch,
                        _ => ColorSpace::Oklab,
                    };
                    parse_interpolate(space, value, self)
                }
                Some(SpecialForm::Length) => crate::expression::forms::length::parse(value, self),
                Some(SpecialForm::Let) => Let::parse(value, self),
                Some(SpecialForm::Literal) => Literal::parse(value, self),
                Some(SpecialForm::Match) => parse_match(value, self),
                Some(SpecialForm::NumberFormat) => NumberFormat::parse(value, self),
                Some(SpecialForm::Step) => Step::parse(value, self),
                Some(
                    form @ (SpecialForm::ToBool
                    | SpecialForm::ToColor
                    | SpecialForm::ToPadding
                    | SpecialForm::ToNum
                    | SpecialForm::ToStr),
                ) => {
                    let ty = match form {
                        SpecialForm::ToBool => Type::Boolean,
                        SpecialForm::ToColor => Type::Color,
                        SpecialForm::ToPadding => Type::Padding,
                        SpecialForm::ToNum => Type::Number,
                        _ => Type::String,
                    };
                    Coercion::parse(ty, value, self)
                }
                Some(SpecialForm::Var) => Var::parse(value, self),
                Some(SpecialForm::Within) => Within::parse(value, self),
                Some(SpecialForm::IndexOf) => IndexOf::parse(value, self),
                Some(SpecialForm::Slice) => Slice::parse(value, self),
                Some(SpecialForm::Semiliteral) => Semiliteral::parse(value, self),
                None => parse_compound_expression(&op, value, self),
            }
        } else {
            Literal::parse(value, self)
        };

        let Some(mut expr) = parsed else {
            debug_assert!(self.has_errors());
            return None;
        };

        let annotate = |expression: Expr, ty: Type, type_annotation: TypeAnnotationOption| -> Expr {
            match type_annotation {
                TypeAnnotationOption::Assert => Assertion::new_expr(ty, vec![expression]),
                TypeAnnotationOption::Coerce => Coercion::new_expr(ty, vec![expression]),
                TypeAnnotationOption::Omit => expression,
            }
        };

        if let Some(expected) = self.expected.clone() {
            let actual = expr.ty();
            if matches!(expected, Type::String | Type::Number | Type::Boolean | Type::Object | Type::Array(_))
                && matches!(actual, Type::Value)
            {
                expr = annotate(expr, expected, type_annotation_option.unwrap_or(TypeAnnotationOption::Assert));
            } else if matches!(
                (&expected, &actual),
                (Type::Color | Type::Formatted | Type::Image, Type::Value | Type::String)
                    | (Type::Padding | Type::NumberArray, Type::Value | Type::Number | Type::Array(_))
                    | (Type::ColorArray, Type::Value | Type::Color | Type::String | Type::Array(_))
                    | (Type::ProjectionDefinition, Type::Value | Type::String | Type::Array(_))
                    | (Type::VariableAnchorOffsetCollection, Type::Value | Type::Array(_))
            ) {
                expr = annotate(expr, expected, type_annotation_option.unwrap_or(TypeAnnotationOption::Coerce));
            } else {
                self.check_type(&actual);
                if self.has_errors() {
                    return None;
                }
            }
        }

        // If an expression's arguments are all constant, we can evaluate it
        // immediately and replace it with a literal value in the
        // parsed/compiled result. Expressions that expect an image should not
        // be resolved here so we can later get the available images.
        if expr.literal_value().is_none() && !matches!(expr.ty(), Type::Image) && is_constant(&expr) {
            let params = EvaluationContext::from_feature(None);
            let evaluated = expr.evaluate(&params);
            let evaluated = match evaluated {
                Ok(v) => v,
                Err(e) => {
                    #[cfg(not(target_family = "wasm"))]
                    self.error(e.message().to_owned());
                    #[cfg(target_family = "wasm")]
                    {
                        let _ = e;
                        self.error_static();
                    }
                    return None;
                }
            };

            // Keep the original expression's array type, even if the
            // evaluated type is more specific.
            return Some(match (expr.ty(), evaluated) {
                (Type::Array(array), Value::Array(items)) => Literal::array(*array, items),
                (_, evaluated) => Expr::literal(evaluated),
            });
        }

        Some(expr)
    }
}

/// Parses an expression from JSON text against `functions`.
#[must_use]
pub fn create_expression_from_str(expr: &str, functions: &Arc<Functions>) -> Option<Expr> {
    let document = crate::conversion::json_write::parse_borrowed(expr).ok()?;
    let mut ctx = ParsingContext::new(functions);
    ctx.parse_expression(&Convertible::from(&document), None)
}

/// Parses an expression against `functions`.
#[must_use]
pub fn create_expression(expr: &Convertible<'_>, functions: &Arc<Functions>) -> Option<Expr> {
    let mut ctx = ParsingContext::new(functions);
    ctx.parse_expression(expr, None)
}

/// Whether `value` is an expression: an array whose first member names an
/// expression form or one of `functions`.
#[must_use]
pub fn is_expression(value: &Convertible<'_>, functions: &Functions) -> bool {
    if !value.is_array() || value.array_length() == 0 {
        return false;
    }
    let Some(name) = value.array_member(0).to_string() else {
        return false;
    };

    is_special_form(&name) || functions.contains(&name)
}
