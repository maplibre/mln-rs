use super::{Converter, Convertible, Error, convert};
use crate::color::Color;
use crate::padding::Padding;
#[cfg(not(target_family = "wasm"))]
use crate::projection::is_registered_projection_name;
use crate::types::{
    AlignmentType, AnchorOffsetPair, CirclePitchScaleType, ColorArray, HillshadeIlluminationAnchorType,
    HillshadeMethodType, IconOverlapType, IconTextFitType, LayerBlendType, LightAnchorType, LineCapType, LineJoinType,
    NumberArray, ProjectionDefinition, RasterResamplingType, ResamplingType, StyleEnum, SymbolAnchorType,
    SymbolHeightAnchorType, SymbolPlacementType, SymbolZOrderType, TextJustifyType, TextRotationAlignmentType,
    TextTransformType, TextWritingModeType, TranslateAnchorType, VariableAnchorOffsetCollection, VisibilityType,
    parse_enum_u8, projection_type_from_name,
};

#[cold]
#[inline(never)]
fn set_err(error: &mut Error, message: &str) {
    error.set(message);
}

macro_rules! val_err {
    ($error:expr, $full:literal) => {
        set_err($error, crate::error::diag_str!("invalid value", $full))
    };
}

impl Converter for bool {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<bool> {
        let converted = value.to_bool();
        if converted.is_none() {
            val_err!(error, "value must be a boolean");
            return None;
        }
        converted
    }
}

impl Converter for f32 {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<f32> {
        let converted = value.to_number();
        if converted.is_none() {
            val_err!(error, "value must be a number");
            return None;
        }
        converted
    }
}

impl Converter for f64 {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<f64> {
        let converted = value.to_double();
        if converted.is_none() {
            val_err!(error, "value must be a number");
            return None;
        }
        converted
    }
}

impl Converter for String {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<String> {
        let converted = value.to_string();
        if converted.is_none() {
            val_err!(error, "value must be a string");
            return None;
        }
        converted
    }
}

#[inline(never)]
fn convert_enum_u8(value: &Convertible<'_>, names: &str, error: &mut Error) -> Option<u8> {
    let Some(string) = value.to_string() else {
        val_err!(error, "value must be a string");
        return None;
    };

    let result = parse_enum_u8(&string, names);
    if result.is_none() {
        val_err!(error, "value must be a valid enumeration value");
    }

    result
}

#[inline(never)]
fn convert_enum_vector_u8(value: &Convertible<'_>, names: &str, error: &mut Error) -> Option<Vec<u8>> {
    if !value.is_array() {
        val_err!(error, "value must be an array");
        return None;
    }

    let mut result = Vec::with_capacity(value.array_length());

    for i in 0..value.array_length() {
        let enum_item = convert_enum_u8(&value.array_member(i), names, error)?;
        result.push(enum_item);
    }

    Some(result)
}

fn convert_enum_vector<T: StyleEnum>(value: &Convertible<'_>, error: &mut Error) -> Option<Vec<T>> {
    convert_enum_vector_u8(value, T::NAMES, error)?.into_iter().map(T::from_u8).collect()
}

// The style's enums, which convert from their string values.
macro_rules! enum_converters {
    ($($t:ty),* $(,)?) => {
        $(impl Converter for $t {
            fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<$t> {
                convert_enum_u8(value, <$t as StyleEnum>::NAMES, error).and_then(<$t as StyleEnum>::from_u8)
            }
        })*
    };
}

enum_converters!(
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
    SymbolAnchorType,
    SymbolHeightAnchorType,
    SymbolPlacementType,
    SymbolZOrderType,
    TextJustifyType,
    TextRotationAlignmentType,
    TextTransformType,
    TranslateAnchorType,
    VisibilityType,
);

impl Converter for Vec<SymbolAnchorType> {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        convert_enum_vector::<SymbolAnchorType>(value, error)
    }
}

impl Converter for Vec<TextWritingModeType> {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        convert_enum_vector::<TextWritingModeType>(value, error)
    }
}

impl Converter for Color {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Color> {
        let Some(string) = value.to_string() else {
            val_err!(error, "value must be a string");
            return None;
        };

        let color = Color::parse(&string);
        if color.is_none() {
            val_err!(error, "value must be a valid color");
            return None;
        }

        color
    }
}

impl Converter for ColorArray {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if !value.is_array() {
            let color = convert::<Color>(value, error)?;
            return Some(ColorArray::new(vec![color]));
        }

        let length = value.array_length();
        let mut result = Vec::with_capacity(length);
        for i in 0..length {
            result.push(convert::<Color>(&value.array_member(i), error)?);
        }
        Some(ColorArray::new(result))
    }
}

impl Converter for NumberArray {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if let Some(number) = value.to_number() {
            return Some(NumberArray::new(vec![number]));
        }

        if !value.is_array() {
            val_err!(error, "value must be a number or an array of numbers");
            return None;
        }

        let mut result = Vec::with_capacity(value.array_length());
        for i in 0..value.array_length() {
            let Some(number) = value.array_member(i).to_number() else {
                val_err!(error, "value must be an array of numbers");
                return None;
            };
            result.push(number);
        }
        Some(NumberArray::new(result))
    }
}

impl Converter for ProjectionDefinition {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<ProjectionDefinition> {
        if let Some(name) = value.to_string() {
            if let Some(kind) = projection_type_from_name(&name) {
                return Some(ProjectionDefinition::new(kind));
            }
            val_err!(
                error,
                "projection type must be mercator, vertical-perspective, globe, identity or a registered \
                 name with a colon or dot"
            );
            return None;
        }
        if value.is_array() && value.array_length() == 3 {
            let from_name = value.array_member(0).to_string();
            let to_name = value.array_member(1).to_string();
            let transition = value.array_member(2).to_double();
            if let (Some(from_name), Some(to_name), Some(transition)) = (from_name, to_name, transition) {
                let from = projection_type_from_name(&from_name);
                let to = projection_type_from_name(&to_name);
                if let (Some(from), Some(to)) = (from, to) {
                    return Some(ProjectionDefinition::between(from, to, transition));
                }
                #[cfg(not(target_family = "wasm"))]
                {
                    let registered = [from_name, to_name].into_iter().find(|name| is_registered_projection_name(name));
                    error.set(match registered {
                        Some(name) => {
                            format!(
                                "the registered projection \"{name}\" works only as a plain name, not in a transition"
                            )
                        }
                        None => "projection type must be mercator, vertical-perspective or globe".to_owned(),
                    });
                }
                #[cfg(target_family = "wasm")]
                {
                    let _ = (from_name, to_name);
                    val_err!(error, "invalid projection");
                }
                return None;
            }
        }
        val_err!(error, "value must be a string or an array of [from, to, transition]");
        None
    }
}

impl Converter for Padding {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Padding> {
        let mut result = None;
        if value.is_array() {
            if value.array_length() > 0
                && value.array_length() <= 4
                && let Some(vector) = <Vec<f32> as Converter>::convert(value, error)
            {
                // `Padding(*vector)`: 1..=4 elements, checked above.
                result = Padding::from_values(&vector);
            }
        } else if let Some(number) = value.to_number() {
            result = Some(Padding::uniform(number));
        }

        if result.is_none() {
            val_err!(error, "value must be a number or an array of numbers (between 1 and 4 elements)");
        }
        result
    }
}

impl Converter for VariableAnchorOffsetCollection {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if !value.is_array() {
            val_err!(error, "value must be an array");
            return None;
        }

        let array_size = value.array_length();
        if array_size < 1 || !array_size.is_multiple_of(2) {
            val_err!(error, "array must contain an even number of elements");
            return None;
        }

        let mut collection = Vec::with_capacity(array_size / 2);
        let mut index = 0;
        while index < array_size {
            let offset_value = value.array_member(index + 1);
            let anchor = <SymbolAnchorType as Converter>::convert(&value.array_member(index), error);

            let Some(anchor) = anchor else {
                val_err!(error, "anchor must be a valid anchor value");
                return None;
            };

            if !offset_value.is_array() {
                val_err!(error, "anchor offset must be an array");
                return None;
            }

            if offset_value.array_length() != 2 {
                val_err!(error, "anchor offset must have two elements");
                return None;
            }

            let x_offset = offset_value.array_member(0).to_number();
            let y_offset = offset_value.array_member(1).to_number();
            let (Some(x_offset), Some(y_offset)) = (x_offset, y_offset) else {
                val_err!(error, "anchor offset must have two numbers");
                return None;
            };

            collection.push(AnchorOffsetPair::new(anchor, [x_offset, y_offset]));
            index += 2;
        }

        Some(VariableAnchorOffsetCollection::new(collection))
    }
}

fn array_message(n: usize) -> String {
    let _ = n;
    crate::error::diag_owned!("invalid value", "value must be an array of {n} numbers")
}

impl<const N: usize> Converter for [f32; N] {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if !value.is_array() || value.array_length() != N {
            error.set(array_message(N));
            return None;
        }

        let mut result = [0.0_f32; N];
        for (i, slot) in result.iter_mut().enumerate() {
            let Some(n) = value.array_member(i).to_number() else {
                error.set(array_message(N));
                return None;
            };
            *slot = n;
        }
        Some(result)
    }
}

impl<const N: usize> Converter for [f64; N] {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if !value.is_array() || value.array_length() != N {
            error.set(array_message(N));
            return None;
        }

        let mut result = [0.0_f64; N];
        for (i, slot) in result.iter_mut().enumerate() {
            let Some(n) = value.array_member(i).to_double() else {
                error.set(array_message(N));
                return None;
            };
            *slot = n;
        }
        Some(result)
    }
}

impl Converter for Vec<f32> {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if !value.is_array() {
            val_err!(error, "value must be an array");
            return None;
        }

        let mut result = Vec::with_capacity(value.array_length());

        for i in 0..value.array_length() {
            let Some(number) = value.array_member(i).to_number() else {
                val_err!(error, "value must be an array of numbers");
                return None;
            };
            result.push(number);
        }

        Some(result)
    }
}

impl Converter for Vec<String> {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        if !value.is_array() {
            val_err!(error, "value must be an array");
            return None;
        }

        let mut result = Vec::with_capacity(value.array_length());

        for i in 0..value.array_length() {
            let Some(string) = value.array_member(i).to_string() else {
                val_err!(error, "value must be an array of strings");
                return None;
            };
            result.push(string);
        }

        Some(result)
    }
}

/// Converts with `crate::expression::formatted::convert_formatted`.
impl Converter for crate::expression::formatted::Formatted {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Self> {
        crate::expression::formatted::convert_formatted(value, error)
    }
}
