use super::{Converter, Convertible, Error};
use crate::sprite::Sprite;

impl Converter for Sprite {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Sprite> {
        let Some(id_value) = value.object_member("id") else {
            error.set(crate::error::diag_str!("invalid sprite", "id must be defined for sprite object"));
            return None;
        };
        let Some(id) = id_value.to_string() else {
            error.set(crate::error::diag_str!("invalid sprite", "sprite id must be a string"));
            return None;
        };

        let Some(url_value) = value.object_member("url") else {
            error.set(crate::error::diag_str!("invalid sprite", "url must be defined for sprite object"));
            return None;
        };
        let Some(sprite_url) = url_value.to_string() else {
            error.set(crate::error::diag_str!("invalid sprite", "sprite url must be a string"));
            return None;
        };

        Some(Sprite::new(id, sprite_url))
    }
}
