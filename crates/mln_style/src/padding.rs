// The `Interpolate` impl for `Padding` is in interpolate.rs.

use crate::feature::Value;

/// A set of four numbers representing padding around a box.
#[derive(Clone, Copy, Debug, Default, PartialEq, mln_wire::Wire)]
pub struct Padding {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl Padding {
    #[must_use]
    pub const fn new(top: f32, right: f32, bottom: f32, left: f32) -> Self {
        Padding { top, right, bottom, left }
    }

    /// Same padding on all sides.
    #[must_use]
    pub const fn uniform(value: f32) -> Self {
        Padding::new(value, value, value, value)
    }

    /// Padding values are in CSS order: top, right, bottom, left; 1 to 4 of
    /// them, as in CSS.
    pub fn from_values(values: &[f32]) -> Result<Self, String> {
        match values.len() {
            1 => Ok(Padding::uniform(values[0])),
            2 => Ok(Padding::new(values[0], values[1], values[0], values[1])),
            3 => Ok(Padding::new(values[0], values[1], values[2], values[1])),
            4 => Ok(Padding::new(values[0], values[1], values[2], values[3])),
            _ => Err("Padding must have between 1 and 4 elements".to_owned()),
        }
    }

    /// Whether any side is nonzero.
    #[must_use]
    pub fn is_nonzero(&self) -> bool {
        self.top != 0.0 || self.right != 0.0 || self.bottom != 0.0 || self.left != 0.0
    }

    /// The edges as `[top, right, bottom, left]`, promoted to `f64`.
    #[must_use]
    pub(crate) fn to_array(self) -> [f64; 4] {
        [f64::from(self.top), f64::from(self.right), f64::from(self.bottom), f64::from(self.left)]
    }

    /// Used by `ValueFactory<Padding>::make()`: floats promote to double.
    #[must_use]
    pub fn serialize(&self) -> Value {
        Value::Array(self.to_array().iter().map(|v| Value::Double(*v)).collect())
    }
}

/// Scales each side.
impl std::ops::Mul<f32> for Padding {
    type Output = Padding;
    fn mul(self, scale: f32) -> Padding {
        Padding::new(self.top * scale, self.right * scale, self.bottom * scale, self.left * scale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_order() {
        assert_eq!(Padding::from_values(&[1.0, 2.0, 3.0]), Ok(Padding::new(1.0, 2.0, 3.0, 2.0)));
        assert_eq!(Padding::from_values(&[1.0, 2.0]), Ok(Padding::new(1.0, 2.0, 1.0, 2.0)));
        assert!(Padding::from_values(&[]).is_err());
    }

    /// A number pads every side; an array of one to four numbers pads the
    /// sides in CSS's order.
    #[test]
    fn style_json_converts_in_css_order() {
        use crate::conversion::{Converter, Convertible, Error};

        let convert = |json: &str| {
            let mut error = Error::default();
            let value: serde_json::Value = serde_json::from_str(json).unwrap();
            <Padding as Converter>::convert(&Convertible::from(&value), &mut error).ok_or(error.message)
        };
        for (json, expected) in [
            ("3", Padding::new(3.0, 3.0, 3.0, 3.0)),
            ("[3.5, 4.5]", Padding::new(3.5, 4.5, 3.5, 4.5)),
            ("[2, 3, 1]", Padding::new(2.0, 3.0, 1.0, 3.0)),
            ("[-2.5, -3.5, -1.0, -0.5]", Padding::new(-2.5, -3.5, -1.0, -0.5)),
        ] {
            assert_eq!(Ok(expected), convert(json), "{json}");
        }
        let error = "value must be a number or an array of numbers (between 1 and 4 elements)";
        for json in ["null", "false", "[]", "[1, 2, 3, 4, 5]", "[true, false]", "[null]", r#"{"foo": 1}"#] {
            assert_eq!(Err(error.to_owned()), convert(json), "{json}");
        }
    }
}
