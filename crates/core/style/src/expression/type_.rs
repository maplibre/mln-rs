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
        if let Some(n) = self.n {
            format!("array<{}, {}>", to_string(&self.item_type), n)
        } else if self.item_type == Type::Value {
            "array".to_owned()
        } else {
            format!("array<{}>", to_string(&self.item_type))
        }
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
        match self {
            Type::Null => "null".to_owned(),
            Type::Number => "number".to_owned(),
            Type::Boolean => "boolean".to_owned(),
            Type::String => "string".to_owned(),
            Type::Color => "color".to_owned(),
            Type::NumberArray => "numberArray".to_owned(),
            Type::ColorArray => "colorArray".to_owned(),
            Type::Padding => "padding".to_owned(),
            Type::ProjectionDefinition => "projectionDefinition".to_owned(),
            Type::VariableAnchorOffsetCollection => "variableAnchorOffsetCollection".to_owned(),
            Type::Object => "object".to_owned(),
            Type::Value => "value".to_owned(),
            Type::Array(a) => a.name(),
            Type::Collator => "collator".to_owned(),
            Type::Formatted => "formatted".to_owned(),
            Type::Error => "error".to_owned(),
            Type::Image => "resolvedImage".to_owned(),
        }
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

/// A type that isn't a subtype of the type expected of it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TypeMismatch {
    pub(crate) expected: Type,
    pub(crate) found: Type,
}

impl fmt::Display for TypeMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Expected {} but found {} instead.", self.expected, self.found)
    }
}

pub(crate) fn check_subtype(expected: &Type, t: &Type) -> Result<(), TypeMismatch> {
    let mismatch = || Err(TypeMismatch { expected: expected.clone(), found: t.clone() });
    if *t == Type::Error {
        return Ok(());
    }

    match expected {
        Type::Array(expected_array) => {
            let Type::Array(actual_array) = t else {
                return mismatch();
            };
            if (actual_array.n.is_none_or(|n| n != 0) || actual_array.item_type != Type::Value)
                && check_subtype(&expected_array.item_type, &actual_array.item_type).is_err()
            {
                return mismatch();
            }
            if expected_array.n.is_some() && expected_array.n != actual_array.n {
                return mismatch();
            }
            Ok(())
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
            | Type::Error => Ok(()),
            Type::Array(actual_array) => {
                if check_subtype(expected, &actual_array.item_type).is_err() {
                    return mismatch();
                }
                Ok(())
            }
            Type::Collator | Type::VariableAnchorOffsetCollection => mismatch(),
        },
        _ => {
            if expected != t {
                return mismatch();
            }
            Ok(())
        }
    }
}

#[cfg(test)]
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
