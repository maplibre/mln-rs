use super::{Converter, Convertible, Error};
use crate::types::Rotation;

impl Converter for Rotation {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Rotation> {
        let Some(converted) = value.to_double() else {
            error.set("value must be a number");
            return None;
        };
        Some(Rotation::new(converted))
    }
}
