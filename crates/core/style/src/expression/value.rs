use std::hash::{Hash, Hasher};

use crate::color::Color;
use crate::expression::formatted::Formatted;
use crate::expression::image::Image;
use crate::expression::locale::collator::Collator;
use crate::expression::type_::Type;
use crate::expression::{EvaluationContext, Expr};
use crate::feature::{Value as FeatureValue, ValueObject, ValueRef as FeatureValueRef};
use crate::geo::LatLng;
use crate::padding::Padding;
use crate::string::to_string_double;
use crate::types::{
    AlignmentType, CirclePitchScaleType, ColorArray, HillshadeIlluminationAnchorType, HillshadeMethodType,
    IconOverlapType, IconTextFitType, LayerBlendType, LightAnchorType, LineCapType, LineJoinType, NumberArray,
    Position, ProjectionDefinition, RasterResamplingType, ResamplingType, RotateAnchorType, Rotation, SymbolAnchorType,
    SymbolHeightAnchorType, SymbolPlacementType, SymbolZOrderType, TextJustifyType, TextRotationAlignmentType,
    TextTransformType, TextWritingModeType, TranslateAnchorType, VariableAnchorOffsetCollection, VisibilityType,
};

/// The object alternative of [`Value`], which iterates in key order.
pub type ObjectType = crate::collections::VecMap<String, Value>;

/// An expression value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Value {
    #[default]
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Color(Color),
    NumberArray(NumberArray),
    ColorArray(ColorArray),
    VariableAnchorOffsetCollection(VariableAnchorOffsetCollection),
    /// Only made while evaluating, so never part of an expression's data.
    Collator(Collator),
    Formatted(Formatted),
    Image(Image),
    Padding(Padding),
    ProjectionDefinition(ProjectionDefinition),
    Array(Vec<Value>),
    Object(ObjectType),
}

/// Encodes primitive, color, image, array, and object values directly and
/// delegates rare typed style values (`NumberArray`, `ColorArray`, `Padding`,
/// `Formatted`, `VariableAnchorOffsetCollection`, `ProjectionDefinition`) to
/// their serialized style-JSON form + expected [`Type`], avoiding binary
/// `Wire` codegen for all of those types.
impl mln_wire::Wire for Value {
    #[inline(never)]
    fn write(&self, w: &mut mln_wire::Writer<'_>) {
        match self {
            Value::Null => mln_wire::write_tag(w, 0),
            Value::Bool(v) => {
                mln_wire::write_tag(w, 1);
                v.write(w);
            }
            Value::Number(v) => {
                mln_wire::write_tag(w, 2);
                v.write(w);
            }
            Value::String(v) => {
                mln_wire::write_tag(w, 3);
                v.write(w);
            }
            Value::Color(v) => {
                mln_wire::write_tag(w, 4);
                v.write(w);
            }
            Value::Image(v) => {
                mln_wire::write_tag(w, 5);
                v.write(w);
            }
            Value::Array(v) => {
                mln_wire::write_tag(w, 6);
                v.write(w);
            }
            Value::Object(v) => {
                mln_wire::write_tag(w, 7);
                v.write(w);
            }
            Value::Collator(_) => {
                w.fail(crate::error::diag_str!("invalid wire", "a collator value doesn't cross").to_owned());
            }
            Value::NumberArray(_)
            | Value::ColorArray(_)
            | Value::VariableAnchorOffsetCollection(_)
            | Value::Formatted(_)
            | Value::Padding(_)
            | Value::ProjectionDefinition(_) => {
                mln_wire::write_tag(w, 8);
                type_of(self).write(w);
                let serialized = to_feature_value(self);
                let expr_val = match self {
                    Value::Formatted(_) => serialized,
                    _ if matches!(serialized, FeatureValue::Array(_)) => {
                        FeatureValue::Array(vec![FeatureValue::String("literal".to_owned()), serialized])
                    }
                    _ => serialized,
                };
                expr_val.write(w);
            }
        }
    }

    #[inline(never)]
    fn read(r: &mut mln_wire::Reader<'_>) -> Option<Self> {
        match r.tag()? {
            0 => Some(Value::Null),
            1 => bool::read(r).map(Value::Bool),
            2 => f64::read(r).map(Value::Number),
            3 => String::read(r).map(Value::String),
            4 => Color::read(r).map(Value::Color),
            5 => Image::read(r).map(Value::Image),
            6 => Vec::<Value>::read(r).map(Value::Array),
            7 => ObjectType::read(r).map(Value::Object),
            8 => {
                let expected = Type::read(r)?;
                let value = FeatureValue::read(r)?;
                let functions = crate::expression::Functions::with_builtins();
                let mut ctx = crate::expression::ParsingContext::with_expected(&functions, expected);
                let Some(expr) = ctx.parse_expression(&crate::conversion::Convertible::from(&value), None) else {
                    return r.fail(crate::error::diag_str!("invalid wire", "invalid expression value"));
                };
                match expr.evaluate(&EvaluationContext::default()) {
                    Ok(v) => Some(v),
                    Err(_) => r.fail(crate::error::diag_str!("invalid wire", "invalid expression value")),
                }
            }
            _ => r.fail_tag(),
        }
    }
}

impl Value {
    /// Javascript's `Number.MAX_SAFE_INTEGER`.
    #[must_use]
    pub(crate) const fn max_safe_integer() -> u64 {
        9_007_199_254_740_991
    }

    #[must_use]
    pub(crate) const fn is_safe_integer_u64(x: u64) -> bool {
        x <= Self::max_safe_integer()
    }

    #[must_use]
    pub(crate) const fn is_safe_integer_i64(x: i64) -> bool {
        x.unsigned_abs() <= Self::max_safe_integer()
    }

    #[must_use]
    pub(crate) fn is_safe_integer_f64(x: f64) -> bool {
        x.abs() <= Self::max_safe_integer() as f64
    }

    #[must_use]
    pub(crate) fn as_number(&self) -> Option<f64> {
        match self {
            Value::Number(n) => Some(*n),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn as_str(&self) -> Option<&str> {
        match self {
            Value::String(s) => Some(s),
            _ => None,
        }
    }
}

impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}
impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Number(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::String(v.to_owned())
    }
}
impl From<String> for Value {
    fn from(v: String) -> Self {
        Value::String(v)
    }
}
impl From<Color> for Value {
    fn from(v: Color) -> Self {
        Value::Color(v)
    }
}
impl From<NumberArray> for Value {
    fn from(v: NumberArray) -> Self {
        Value::NumberArray(v)
    }
}
impl From<ColorArray> for Value {
    fn from(v: ColorArray) -> Self {
        Value::ColorArray(v)
    }
}
impl From<Padding> for Value {
    fn from(v: Padding) -> Self {
        Value::Padding(v)
    }
}
impl From<ProjectionDefinition> for Value {
    fn from(v: ProjectionDefinition) -> Self {
        Value::ProjectionDefinition(v)
    }
}
impl From<VariableAnchorOffsetCollection> for Value {
    fn from(v: VariableAnchorOffsetCollection) -> Self {
        Value::VariableAnchorOffsetCollection(v)
    }
}
impl From<Collator> for Value {
    fn from(v: Collator) -> Self {
        Value::Collator(v)
    }
}
impl From<Formatted> for Value {
    fn from(v: Formatted) -> Self {
        Value::Formatted(v)
    }
}
impl From<Image> for Value {
    fn from(v: Image) -> Self {
        Value::Image(v)
    }
}
impl From<Vec<Value>> for Value {
    fn from(v: Vec<Value>) -> Self {
        Value::Array(v)
    }
}
impl From<ObjectType> for Value {
    fn from(v: ObjectType) -> Self {
        Value::Object(v)
    }
}

/// Feeds `state` the value, so that values that `==` each other hash alike:
/// a null, boolean, number or string in full, an array by its elements, and
/// any other value by its variant alone.
pub(crate) fn hash_value(value: &Value, mut state: &mut dyn Hasher) {
    std::mem::discriminant(value).hash(&mut state);
    match value {
        Value::Bool(b) => b.hash(&mut state),
        // 0.0 == -0.0.
        Value::Number(n) => (if *n == 0.0 { 0.0_f64 } else { *n }).to_bits().hash(&mut state),
        Value::String(s) => s.hash(&mut state),
        Value::Array(values) => {
            values.len().hash(&mut state);
            for value in values {
                hash_value(value, state);
            }
        }
        _ => {}
    }
}

#[must_use]
pub fn type_of(value: &Value) -> Type {
    match value {
        Value::Bool(_) => Type::Boolean,
        Value::Number(_) => Type::Number,
        Value::String(_) => Type::String,
        Value::Color(_) => Type::Color,
        Value::NumberArray(_) => Type::NumberArray,
        Value::ColorArray(_) => Type::ColorArray,
        Value::Padding(_) => Type::Padding,
        Value::ProjectionDefinition(_) => Type::ProjectionDefinition,
        Value::VariableAnchorOffsetCollection(_) => Type::VariableAnchorOffsetCollection,
        Value::Collator(_) => Type::Collator,
        Value::Formatted(_) => Type::Formatted,
        Value::Image(_) => Type::Image,
        Value::Null => Type::Null,
        Value::Object(_) => Type::Object,
        Value::Array(arr) => {
            let mut item_type: Option<Type> = None;
            for item in arr {
                let t = type_of(item);
                match &item_type {
                    None => item_type = Some(t),
                    Some(it) if *it == t => {}
                    Some(_) => {
                        item_type = Some(Type::Value);
                        break;
                    }
                }
            }

            Type::array_n(item_type.unwrap_or(Type::Value), arr.len())
        }
    }
}

/// Converts a value to a string as the style spec's `to-string` does:
/// strings, numbers and booleans as ECMAScript's `String(value)`, colors as
/// `rgba(...)`, `null` as `""`, and every other value as [`stringify()`]
/// writes it.
#[must_use]
pub(crate) fn to_string(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => to_string_double(*n),
        Value::Color(c) => c.stringify(),                          // avoid quoting
        Value::VariableAnchorOffsetCollection(v) => v.stringify(), // avoid quoting
        Value::Formatted(f) => f.to_plain_string(),
        Value::Image(i) => i.id().to_owned(),
        Value::String(s) => s.clone(), // avoid quoting
        v => stringify(v),
    }
}

/// `value` as ECMAScript's `JSON.stringify(value)` writes it, which the style
/// spec's `to-string` names: compact, with ECMAScript's number formatting,
/// and `null` for NaN and infinities.
#[must_use]
pub fn stringify(value: &Value) -> String {
    crate::conversion::json_write::stringify_expr_value(value)
}

#[must_use]
pub fn from_feature_value(value: &FeatureValue) -> Value {
    from_feature_value_ref(value.into())
}

/// [`from_feature_value`] for a borrowed value.
pub(crate) fn from_feature_value_ref(value: FeatureValueRef<'_>) -> Value {
    match value {
        FeatureValueRef::Array(v) => {
            let mut out = Vec::with_capacity(v.len());
            for item in v {
                out.push(from_feature_value(item));
            }
            Value::Array(out)
        }
        FeatureValueRef::Object(v) => {
            let mut out = ObjectType::new();
            for (k, val) in v {
                out.insert(k.clone(), from_feature_value(val));
            }
            Value::Object(out)
        }
        FeatureValueRef::String(s) => Value::String(s.to_owned()),
        FeatureValueRef::Bool(b) => Value::Bool(b),
        FeatureValueRef::Null => Value::Null,
        FeatureValueRef::Double(v) => Value::Number(v),
        FeatureValueRef::Uint(v) => Value::Number(v as f64),
        FeatureValueRef::Int(v) => Value::Number(v as f64),
    }
}

#[must_use]
pub fn to_feature_value(value: &Value) -> FeatureValue {
    match value {
        Value::Color(color) => color.serialize(),
        Value::NumberArray(numbers) => numbers.serialize(),
        Value::ColorArray(colors) => colors.serialize(),
        Value::Padding(padding) => padding.serialize(),
        Value::ProjectionDefinition(projection) => projection.serialize(),
        Value::VariableAnchorOffsetCollection(anchor_offset) => anchor_offset.serialize(),
        Value::Collator(_) => {
            // A collator has no feature value form.
            debug_assert!(false, "to_feature_value of a Collator");
            FeatureValue::Null
        }
        Value::Formatted(formatted) => {
            // Serialization strategy for Formatted objects is to return the
            // constant expression that would generate them.
            let mut serialized = vec![FeatureValue::String("format".to_owned())];
            for section in &formatted.sections {
                let mut options = ValueObject::new();
                if let Some(vertical_align) = section.vertical_align {
                    options
                        .insert("vertical-align".to_owned(), FeatureValue::String(vertical_align.as_str().to_owned()));
                }

                if let Some(image) = &section.image {
                    serialized.push(FeatureValue::Array(vec![
                        FeatureValue::String("image".to_owned()),
                        FeatureValue::String(image.id().to_owned()),
                    ]));
                    if !options.is_empty() {
                        serialized.push(FeatureValue::Object(options));
                    }
                    continue;
                }

                serialized.push(FeatureValue::String(section.text.clone()));

                if let Some(font_scale) = section.font_scale {
                    options.insert("font-scale".to_owned(), FeatureValue::Double(font_scale));
                }

                if let Some(font_stack) = &section.font_stack {
                    let mut fonts = Vec::with_capacity(font_stack.len());
                    for f in font_stack {
                        fonts.push(FeatureValue::String(f.clone()));
                    }
                    options.insert(
                        "text-font".to_owned(),
                        FeatureValue::Array(vec![
                            FeatureValue::String("literal".to_owned()),
                            FeatureValue::Array(fonts),
                        ]),
                    );
                }

                if let Some(text_color) = &section.text_color {
                    options.insert("text-color".to_owned(), text_color.serialize());
                }

                serialized.push(FeatureValue::Object(options));
            }
            FeatureValue::Array(serialized)
        }
        Value::Image(i) => i.to_value(),
        Value::Array(values) => {
            let mut out = Vec::with_capacity(values.len());
            for item in values {
                out.push(to_feature_value(item));
            }
            FeatureValue::Array(out)
        }
        Value::Object(values) => {
            let mut out = ValueObject::new();
            for (k, v) in values {
                out.insert(k.clone(), to_feature_value(v));
            }
            FeatureValue::Object(out)
        }
        Value::Null => FeatureValue::Null,
        Value::Bool(b) => FeatureValue::Bool(*b),
        Value::Number(d) => FeatureValue::Double(*d),
        Value::String(s) => FeatureValue::String(s.clone()),
    }
}

/// Conversions between a style value type and expression `Value`s, and the
/// type's expression type.
pub trait ValueConverter: Sized {
    fn expression_type() -> Type;
    fn to_expression_value(&self) -> Value;
    fn from_expression_value(value: &Value) -> Option<Self>;

    /// Whether values of this type can interpolate between stops, used as the
    /// default for properties declared with `derive(PropertySet)`.
    const INTERPOLATED: bool = false;

    /// Whether this value type is [`Image`](crate::expression::image::Image).
    #[doc(hidden)]
    const IS_IMAGE: bool = false;

    /// NUL-separated style-spec variant names for `#[repr(u8)]` style enums so
    /// generic property code shares one non-generic `u8` implementation.
    #[doc(hidden)]
    const ENUM_NAMES: Option<&'static str> = None;

    #[doc(hidden)]
    #[must_use]
    fn from_enum_u8(_index: u8) -> Option<Self> {
        None
    }

    #[doc(hidden)]
    fn to_enum_u8(&self) -> u8 {
        0
    }

    /// Evaluates `expression`, of this type, to a `Self`: `None` when it
    /// fails or gives another type. The types that typed evaluation covers
    /// skip building a [`Value`].
    #[must_use]
    fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
        Self::from_expression_value(&expression.evaluate(context).ok()?)
    }

    /// Evaluates a [`PropertyExpressionBase`](crate::property::expression::PropertyExpressionBase)
    /// to `Self`, falling back to its legacy `default_value` and then
    /// `final_default`. Style enums override this to share one non-generic
    /// `u8` evaluator.
    #[doc(hidden)]
    #[must_use]
    fn evaluate_property(
        base: &crate::property::expression::PropertyExpressionBase,
        context: &EvaluationContext<'_>,
        final_default: Self,
    ) -> Self {
        #[cfg(target_arch = "wasm32")]
        {
            if let Some(value) = base.evaluate_value(context).as_ref().and_then(Self::from_expression_value) {
                return value;
            }
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let effective = base.effective_context(context);
            if let Some(value) = Self::evaluate(base.expression(), &effective) {
                return value;
            }
        }
        base.default_value().and_then(Self::from_expression_value).unwrap_or(final_default)
    }
}

#[must_use]
pub fn from_expression_value<T: ValueConverter>(value: &Value) -> Option<T> {
    T::from_expression_value(value)
}

#[must_use]
pub fn from_expression_values<T: ValueConverter>(values: &[Option<Value>]) -> Vec<Option<T>> {
    let mut out = Vec::with_capacity(values.len());
    for value in values {
        out.push(value.as_ref().and_then(from_expression_value::<T>));
    }
    out
}

impl ValueConverter for Value {
    fn expression_type() -> Type {
        Type::Value
    }
    fn to_expression_value(&self) -> Value {
        self.clone()
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        Some(value.clone())
    }
}

impl ValueConverter for FeatureValue {
    // A feature value can hold any expression value but a collator.
    fn expression_type() -> Type {
        Type::Value
    }
    fn to_expression_value(&self) -> Value {
        from_feature_value(self)
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        Some(to_feature_value(value))
    }
}

/// A number property takes NaN as no value, so that it falls back to its
/// default.
impl ValueConverter for f32 {
    const INTERPOLATED: bool = true;
    fn expression_type() -> Type {
        Type::Number
    }
    fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
        f64::evaluate(expression, context).map(|n| n as f32)
    }
    fn to_expression_value(&self) -> Value {
        Value::Number(f64::from(*self))
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        f64::from_expression_value(value).map(|d| d as f32)
    }
}

/// A number property takes NaN as no value, so that it falls back to its
/// default.
impl ValueConverter for f64 {
    const INTERPOLATED: bool = true;
    fn expression_type() -> Type {
        Type::Number
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
        if !expression.has_type(&Type::Number) {
            return Self::from_expression_value(&expression.evaluate(context).ok()?);
        }
        expression.eval_num(context).ok().filter(|n| !n.is_nan())
    }
    fn to_expression_value(&self) -> Value {
        Value::Number(*self)
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        value.as_number().filter(|n| !n.is_nan())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn evaluate_bool(expression: &Expr, context: &EvaluationContext<'_>) -> Option<bool> {
    expression.eval_bool(context).ok()
}

#[cfg(not(target_arch = "wasm32"))]
fn evaluate_string(expression: &Expr, context: &EvaluationContext<'_>) -> Option<String> {
    expression.eval_str(context).ok().map(std::borrow::Cow::into_owned)
}

macro_rules! simple_value_converter {
    ($t:ty, $variant:ident, $ty:expr) => {
        simple_value_converter!($t, $variant, $ty, false);
    };
    ($t:ty, $variant:ident, $ty:expr, interpolated) => {
        simple_value_converter!($t, $variant, $ty, true);
    };
    ($t:ty, $variant:ident, $ty:expr, $interpolated:expr) => {
        impl ValueConverter for $t {
            const INTERPOLATED: bool = $interpolated;
            fn expression_type() -> Type {
                $ty
            }
            fn to_expression_value(&self) -> Value {
                Value::$variant(self.clone())
            }
            fn from_expression_value(value: &Value) -> Option<Self> {
                match value {
                    Value::$variant(v) => Some(v.clone()),
                    _ => None,
                }
            }
        }
    };
    ($t:ty, $variant:ident, $ty:expr, $interpolated:expr, $evaluate:path) => {
        impl ValueConverter for $t {
            const INTERPOLATED: bool = $interpolated;
            fn expression_type() -> Type {
                $ty
            }
            #[cfg(not(target_arch = "wasm32"))]
            fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
                if !expression.has_type(&$ty) {
                    return Self::from_expression_value(&expression.evaluate(context).ok()?);
                }
                $evaluate(expression, context)
            }
            fn to_expression_value(&self) -> Value {
                Value::$variant(self.clone())
            }
            fn from_expression_value(value: &Value) -> Option<Self> {
                match value {
                    Value::$variant(v) => Some(v.clone()),
                    _ => None,
                }
            }
        }
    };
}

simple_value_converter!(bool, Bool, Type::Boolean, false, evaluate_bool);
simple_value_converter!(String, String, Type::String, false, evaluate_string);
impl ValueConverter for Color {
    const INTERPOLATED: bool = true;
    fn expression_type() -> Type {
        Type::Color
    }
    #[cfg(not(target_arch = "wasm32"))]
    fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
        if !expression.has_type(&Type::Color) {
            return Self::from_expression_value(&expression.evaluate(context).ok()?);
        }
        expression.eval_color(context).ok()
    }
    fn to_expression_value(&self) -> Value {
        Value::Color(*self)
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        match value {
            Value::Color(v) => Some(*v),
            _ => None,
        }
    }
}
simple_value_converter!(NumberArray, NumberArray, Type::NumberArray, interpolated);
simple_value_converter!(ColorArray, ColorArray, Type::ColorArray, interpolated);
simple_value_converter!(Padding, Padding, Type::Padding, interpolated);
simple_value_converter!(ProjectionDefinition, ProjectionDefinition, Type::ProjectionDefinition, interpolated);
simple_value_converter!(
    VariableAnchorOffsetCollection,
    VariableAnchorOffsetCollection,
    Type::VariableAnchorOffsetCollection,
    interpolated
);
simple_value_converter!(Collator, Collator, Type::Collator);
simple_value_converter!(Formatted, Formatted, Type::Formatted);
impl ValueConverter for Image {
    const IS_IMAGE: bool = true;
    fn expression_type() -> Type {
        Type::Image
    }
    fn to_expression_value(&self) -> Value {
        Value::Image(self.clone())
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        match value {
            Value::Image(v) => Some(v.clone()),
            _ => None,
        }
    }
}
simple_value_converter!(ObjectType, Object, Type::Object);

impl<T: ValueConverter> ValueConverter for Vec<T> {
    fn expression_type() -> Type {
        Type::array(T::expression_type())
    }
    fn to_expression_value(&self) -> Value {
        let mut out = Vec::with_capacity(self.len());
        for item in self {
            out.push(item.to_expression_value());
        }
        Value::Array(out)
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        let Value::Array(v) = value else {
            return None;
        };
        let mut out = Vec::with_capacity(v.len());
        for item in v {
            out.push(T::from_expression_value(item)?);
        }
        Some(out)
    }
}

impl<T: ValueConverter, const N: usize> ValueConverter for [T; N] {
    const INTERPOLATED: bool = T::INTERPOLATED;
    fn expression_type() -> Type {
        Type::array_n(T::expression_type(), N)
    }
    fn to_expression_value(&self) -> Value {
        let mut out = Vec::with_capacity(N);
        for item in self {
            out.push(item.to_expression_value());
        }
        Value::Array(out)
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        let Value::Array(v) = value else {
            return None;
        };
        if v.len() != N {
            return None;
        }
        let mut items = Vec::with_capacity(N);
        for item in v {
            items.push(T::from_expression_value(item)?);
        }
        items.try_into().ok()
    }
}

impl ValueConverter for Position {
    const INTERPOLATED: bool = true;
    fn expression_type() -> Type {
        Type::array_n(Type::Number, 3)
    }
    fn to_expression_value(&self) -> Value {
        self.spherical().to_expression_value()
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        <[f32; 3]>::from_expression_value(value).map(Position::new)
    }
}

impl ValueConverter for Rotation {
    const INTERPOLATED: bool = true;
    fn expression_type() -> Type {
        Type::Number
    }
    fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
        f64::evaluate(expression, context).map(Rotation::new)
    }
    fn to_expression_value(&self) -> Value {
        self.angle().to_expression_value()
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        f64::from_expression_value(value).map(Rotation::new)
    }
}

/// `[longitude, latitude]`, as the style spec writes a coordinate.
impl ValueConverter for LatLng {
    const INTERPOLATED: bool = true;
    fn expression_type() -> Type {
        Type::array_n(Type::Number, 2)
    }
    fn to_expression_value(&self) -> Value {
        Value::Array(vec![Value::Number(self.longitude()), Value::Number(self.latitude())])
    }
    fn from_expression_value(value: &Value) -> Option<Self> {
        let [longitude, latitude] = <[f64; 2]>::from_expression_value(value)?;
        LatLng::new(latitude, longitude).ok()
    }
}

#[inline(never)]
fn evaluate_enum_u8(expression: &Expr, context: &EvaluationContext<'_>, names: &str) -> Option<u8> {
    #[cfg(not(target_arch = "wasm32"))]
    if expression.has_type(&Type::String) {
        return crate::types::parse_enum_u8(&expression.eval_str(context).ok()?, names);
    }
    from_expr_enum_u8(&expression.evaluate(context).ok()?, names)
}

#[inline(never)]
fn from_expr_enum_u8(value: &Value, names: &str) -> Option<u8> {
    match value {
        Value::String(v) => crate::types::parse_enum_u8(v, names),
        _ => None,
    }
}

#[inline(never)]
fn to_expr_enum(name: &str) -> Value {
    Value::String(name.to_owned())
}

macro_rules! enum_value_converter {
    ($($t:ty),* $(,)?) => {
        $(
            impl ValueConverter for $t {
                const ENUM_NAMES: Option<&'static str> = Some(<$t as crate::types::StyleEnum>::NAMES);

                fn from_enum_u8(index: u8) -> Option<Self> {
                    <$t as crate::types::StyleEnum>::from_u8(index)
                }

                fn to_enum_u8(&self) -> u8 {
                    <$t as crate::types::StyleEnum>::to_u8(*self)
                }

                fn expression_type() -> Type {
                    Type::String
                }
                fn evaluate(expression: &Expr, context: &EvaluationContext<'_>) -> Option<Self> {
                    use crate::types::StyleEnum;
                    evaluate_enum_u8(expression, context, Self::NAMES).and_then(Self::from_u8)
                }
                fn to_expression_value(&self) -> Value {
                    to_expr_enum(self.as_str())
                }
                fn from_expression_value(value: &Value) -> Option<Self> {
                    use crate::types::StyleEnum;
                    from_expr_enum_u8(value, Self::NAMES).and_then(Self::from_u8)
                }
                fn evaluate_property(
                    base: &crate::property::expression::PropertyExpressionBase,
                    context: &EvaluationContext<'_>,
                    final_default: Self,
                ) -> Self {
                    use crate::types::StyleEnum;
                    Self::from_u8(base.evaluate_enum(context, Self::NAMES, final_default.to_u8()))
                        .unwrap_or(final_default)
                }
            }
        )*
    };
}

enum_value_converter!(
    AlignmentType,
    CirclePitchScaleType,
    HillshadeIlluminationAnchorType,
    HillshadeMethodType,
    IconOverlapType,
    IconTextFitType,
    LayerBlendType,
    LightAnchorType,
    LineCapType,
    LineJoinType,
    RasterResamplingType,
    ResamplingType,
    RotateAnchorType,
    SymbolAnchorType,
    SymbolHeightAnchorType,
    SymbolPlacementType,
    SymbolZOrderType,
    TextJustifyType,
    TextRotationAlignmentType,
    TextTransformType,
    TextWritingModeType,
    TranslateAnchorType,
    VisibilityType,
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_integers() {
        assert!(Value::is_safe_integer_f64(9_007_199_254_740_991.0));
        assert!(!Value::is_safe_integer_f64(9_007_199_254_740_992.0));
        assert!(!Value::is_safe_integer_i64(i64::MIN));
    }

    /// `to-string` writes a number as ECMAScript's `String(n)`, and an array
    /// or object as its `JSON.stringify`, as the style spec says.
    #[test]
    fn to_string_formats_numbers_as_javascript() {
        let n = Value::Number;
        assert_eq!(to_string(&n(1.0)), "1");
        assert_eq!(to_string(&n(1e21)), "1e+21");
        assert_eq!(to_string(&n(f64::NAN)), "NaN");
        let array = Value::Array(vec![n(1.0), n(0.5), n(1e10), n(f64::INFINITY)]);
        assert_eq!(to_string(&array), "[1,0.5,10000000000,null]");
        let object = Value::Object([("a\n".to_owned(), n(-0.0))].into_iter().collect());
        assert_eq!(to_string(&object), r#"{"a\n":0}"#);
    }
}
