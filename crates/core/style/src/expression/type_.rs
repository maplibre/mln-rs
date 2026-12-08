// The module is `type_` because `type` is a Rust keyword.

use std::fmt;

/// The type of an expression's value.
#[derive(Clone, Debug, PartialEq, Eq, Hash, mln_wire::Wire)]
pub enum Type {
    Null,
    Number,
    Boolean,
    String,
    Color,
    NumberArray,
    ColorArray,
    Padding,
    ProjectionDefinition,
    VariableAnchorOffsetCollection,
    Object,
    Value,
    Array(Box<Array>),
    Collator,
    Formatted,
    Error,
    Image,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, mln_wire::Wire)]
pub struct Array {
    pub item_type: Type,
    pub n: Option<usize>,
}

impl Array {
    #[must_use]
    pub(crate) fn new(item_type: Type) -> Self {
        Array { item_type, n: None }
    }

    #[must_use]
    pub(crate) fn with_n(item_type: Type, n: Option<usize>) -> Self {
        Array { item_type, n }
    }

    #[must_use]
    pub(crate) fn name(&self) -> String {
        let mut out = String::from("array");
        if self.n.is_some() || self.item_type != Type::Value {
            out.push('<');
            out.push_str(&to_string(&self.item_type));
            if let Some(mut n) = self.n {
                out.push_str(", ");
                let mut buf = [0u8; 20];
                let mut i = buf.len();
                loop {
                    i -= 1;
                    buf[i] = b'0' + (n % 10) as u8;
                    n /= 10;
                    if n == 0 {
                        break;
                    }
                }
                if let Ok(digits) = std::str::from_utf8(&buf[i..]) {
                    out.push_str(digits);
                }
            }
            out.push('>');
        }
        out
    }
}

impl From<Array> for Type {
    fn from(a: Array) -> Self {
        Type::Array(Box::new(a))
    }
}

impl Type {
    #[must_use]
    pub fn array(item_type: Type) -> Type {
        Array::new(item_type).into()
    }

    #[must_use]
    pub fn array_n(item_type: Type, n: usize) -> Type {
        Array::with_n(item_type, Some(n)).into()
    }

    #[must_use]
    pub(crate) fn is_array(&self) -> bool {
        matches!(self, Type::Array(_))
    }

    #[must_use]
    pub(crate) fn as_array(&self) -> Option<&Array> {
        match self {
            Type::Array(a) => Some(a),
            _ => None,
        }
    }

    #[must_use]
    pub(crate) fn name(&self) -> String {
        if let Type::Array(a) = self {
            return a.name();
        }
        let s = match self {
            Type::Null => "null",
            Type::Number => "number",
            Type::Boolean => "boolean",
            Type::String => "string",
            Type::Color => "color",
            Type::NumberArray => "numberArray",
            Type::ColorArray => "colorArray",
            Type::Padding => "padding",
            Type::ProjectionDefinition => "projectionDefinition",
            Type::VariableAnchorOffsetCollection => "variableAnchorOffsetCollection",
            Type::Object => "object",
            Type::Value => "value",
            Type::Array(_) => "array",
            Type::Collator => "collator",
            Type::Formatted => "formatted",
            Type::Error => "error",
            Type::Image => "resolvedImage",
        };
        s.to_owned()
    }
}

#[must_use]
pub fn to_string(t: &Type) -> String {
    t.name()
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.name())
    }
}

/// Whether `t` is a subtype of `expected`: whether a value of type `t` may be
/// used where `expected` is.
#[must_use]
pub(crate) fn is_subtype(expected: &Type, t: &Type) -> bool {
    if *t == Type::Error {
        return true;
    }
    match expected {
        Type::Array(expected_array) => {
            let Type::Array(actual_array) = t else {
                return false;
            };
            if (actual_array.n.is_none_or(|n| n != 0) || actual_array.item_type != Type::Value)
                && !is_subtype(&expected_array.item_type, &actual_array.item_type)
            {
                return false;
            }
            expected_array.n.is_none() || expected_array.n == actual_array.n
        }
        Type::Value => match t {
            Type::Null
            | Type::Boolean
            | Type::Number
            | Type::String
            | Type::Object
            | Type::Color
            | Type::NumberArray
            | Type::ColorArray
            | Type::Padding
            | Type::ProjectionDefinition
            | Type::Formatted
            | Type::Image
            | Type::Value
            | Type::Error => true,
            Type::Array(actual_array) => is_subtype(expected, &actual_array.item_type),
            Type::Collator | Type::VariableAnchorOffsetCollection => false,
        },
        _ => expected == t,
    }
}

/// A type that isn't a subtype of the type expected of it.
#[cfg(not(target_family = "wasm"))]
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeMismatch {
    pub(crate) expected: Type,
    pub(crate) found: Type,
}

#[cfg(not(target_family = "wasm"))]
impl fmt::Display for TypeMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Expected {} but found {} instead.", self.expected, self.found)
    }
}

/// [`is_subtype`], with the mismatch that names both whole types when it
/// isn't. On `wasm32`, callers use [`is_subtype`] and report a static message.
#[cfg(not(target_family = "wasm"))]
pub(crate) fn check_subtype(expected: &Type, t: &Type) -> Result<(), TypeMismatch> {
    if is_subtype(expected, t) { Ok(()) } else { Err(TypeMismatch { expected: expected.clone(), found: t.clone() }) }
}

#[cfg(all(test, not(target_family = "wasm")))]
mod tests {
    use super::*;

    #[test]
    fn value_holds_every_type_but_collators_and_anchor_offsets() {
        let array = |item_type, n| Type::from(Array::with_n(item_type, n));

        for held in [
            Type::Null,
            Type::Boolean,
            Type::Number,
            Type::String,
            Type::Object,
            Type::Color,
            Type::NumberArray,
            Type::ColorArray,
            Type::Padding,
            Type::ProjectionDefinition,
            Type::Formatted,
            Type::Image,
            Type::Value,
            Type::Error,
            array(Type::Value, Some(0)),
            array(Type::Number, Some(2)),
            array(array(Type::Error, None), None),
        ] {
            assert_eq!(check_subtype(&Type::Value, &held), Ok(()), "{held}");
        }

        // The mismatch names the whole type, not the item an array failed on.
        for other in [
            Type::Collator,
            Type::VariableAnchorOffsetCollection,
            array(Type::Collator, Some(0)),
            array(array(Type::VariableAnchorOffsetCollection, None), None),
        ] {
            let mismatch = TypeMismatch { expected: Type::Value, found: other.clone() };
            assert_eq!(check_subtype(&Type::Value, &other), Err(mismatch), "{other}");
        }
    }
}
