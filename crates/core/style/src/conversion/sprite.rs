use super::{Converter, Convertible, Error};
use crate::collections::VecMap;
use crate::image::{ImageContent, ImageStretches, TextFit};
use crate::sprite::{
    SVG_ASSETS_EXTENSION, SVG_SDF_EXTENSION, SVG_TYPE_EXTENSION, Sprite, SvgAsset, SvgAssetSource, SvgSprite,
};

impl Converter for Sprite {
    fn convert(value: &Convertible<'_>, error: &mut Error) -> Option<Sprite> {
        convert_sprite_with(value, false, error)
    }
}

/// Converts a sprite object, enforcing `experimental_style` for SVG sprite
/// extensions (`org.maplibre.mlnrs:type`, `org.maplibre.mlnrs:assets`, and
/// `org.maplibre.mlnrs:sdf`).
pub(crate) fn convert_sprite_with(
    value: &Convertible<'_>,
    experimental_style: bool,
    error: &mut Error,
) -> Option<Sprite> {
    let type_value = value.object_member(SVG_TYPE_EXTENSION);
    let assets_value = value.object_member(SVG_ASSETS_EXTENSION);
    let sdf_value = value.object_member(SVG_SDF_EXTENSION);

    if !experimental_style
        && let Some(ext) = type_value
            .as_ref()
            .map(|_| SVG_TYPE_EXTENSION)
            .or_else(|| assets_value.as_ref().map(|_| SVG_ASSETS_EXTENSION))
            .or_else(|| sdf_value.as_ref().map(|_| SVG_SDF_EXTENSION))
    {
        error.message = format!("sprite: enable experimental style features to use '{ext}'");
        return None;
    }

    let Some(id_value) = value.object_member("id") else {
        error.message = "id must be defined for sprite object".to_owned();
        return None;
    };
    let Some(id) = id_value.to_string() else {
        error.message = "sprite id must be a string".to_owned();
        return None;
    };

    if let Some(type_value) = type_value {
        let Some(kind) = type_value.to_string() else {
            error.message = format!("sprite {SVG_TYPE_EXTENSION} must be a string");
            return None;
        };
        if kind != "svg" {
            error.message = format!("sprite {SVG_TYPE_EXTENSION} must be \"svg\"");
            return None;
        }

        let sprite_url = match value.object_member("url") {
            Some(url_value) => {
                let Some(url) = url_value.to_string() else {
                    error.message = "sprite url must be a string".to_owned();
                    return None;
                };
                url
            }
            None => String::new(),
        };

        let sdf = match sdf_value {
            Some(sdf_value) => {
                let Some(flag) = sdf_value.to_bool() else {
                    error.message = format!("sprite {SVG_SDF_EXTENSION} must be a boolean");
                    return None;
                };
                flag
            }
            None => false,
        };

        let mut assets = VecMap::new();
        let has_assets = assets_value.is_some();
        if let Some(assets_value) = assets_value {
            if !assets_value.is_object() {
                error.message = format!("sprite {SVG_ASSETS_EXTENSION} must be an object");
                return None;
            }
            if let Some(err) = assets_value.each_member(|name, entry| {
                let mut entry_err = Error::default();
                let Some(asset) = convert_svg_asset(name, entry, &mut entry_err) else {
                    return Some(entry_err);
                };
                assets.insert(name.to_owned(), asset);
                None
            }) {
                *error = err;
                return None;
            }
        }

        if sprite_url.is_empty() && !has_assets {
            error.message = format!("svg sprite must define at least one of 'url' or '{SVG_ASSETS_EXTENSION}'");
            return None;
        }

        return Some(Sprite::new_svg(id, sprite_url, SvgSprite { sdf, assets }));
    }

    if assets_value.is_some() || sdf_value.is_some() {
        error.message =
            format!("'{SVG_ASSETS_EXTENSION}' and '{SVG_SDF_EXTENSION}' require '{SVG_TYPE_EXTENSION}' to be \"svg\"");
        return None;
    }

    let Some(url_value) = value.object_member("url") else {
        error.message = "url must be defined for sprite object".to_owned();
        return None;
    };
    let Some(sprite_url) = url_value.to_string() else {
        error.message = "sprite url must be a string".to_owned();
        return None;
    };

    Some(Sprite::new(id, sprite_url))
}

fn convert_svg_asset(name: &str, value: &Convertible<'_>, error: &mut Error) -> Option<SvgAsset> {
    if let Some(text) = value.to_string() {
        let source =
            if text.trim_start().starts_with('<') { SvgAssetSource::Inline(text) } else { SvgAssetSource::Url(text) };
        return Some(SvgAsset::new(source));
    }

    if !value.is_object() {
        error.message = format!("svg asset '{name}' must be a string or an object");
        return None;
    }

    let url = value.object_member("url");
    let svg = value.object_member("svg");
    let source = match (url, svg) {
        (Some(_), Some(_)) => {
            error.message = format!("svg asset '{name}' cannot define both 'url' and 'svg'");
            return None;
        }
        (Some(url_val), None) => {
            let Some(url) = url_val.to_string() else {
                error.message = format!("svg asset '{name}' url must be a string");
                return None;
            };
            SvgAssetSource::Url(url)
        }
        (None, Some(svg_val)) => {
            let Some(svg) = svg_val.to_string() else {
                error.message = format!("svg asset '{name}' svg must be a string");
                return None;
            };
            SvgAssetSource::Inline(svg)
        }
        (None, None) => {
            error.message = format!("svg asset '{name}' must define 'url' or 'svg'");
            return None;
        }
    };

    let mut asset = SvgAsset::new(source);

    if let Some(sdf_val) = value.object_member("sdf") {
        let Some(flag) = sdf_val.to_bool() else {
            error.message = format!("svg asset '{name}' sdf must be a boolean");
            return None;
        };
        asset.sdf = Some(flag);
    }

    if let Some(ratio_val) = value.object_member("pixelRatio") {
        let Some(ratio) = ratio_val.to_number().filter(|r| r.is_finite() && *r > 0.0 && *r <= 10.0) else {
            error.message = format!("svg asset '{name}' pixelRatio must be a number in (0, 10]");
            return None;
        };
        asset.pixel_ratio = Some(ratio);
    }

    if let Some(val) = value.object_member("stretchX") {
        asset.stretch_x = convert_stretches(name, "stretchX", &val, error)?;
    }
    if let Some(val) = value.object_member("stretchY") {
        asset.stretch_y = convert_stretches(name, "stretchY", &val, error)?;
    }
    if let Some(val) = value.object_member("content") {
        asset.content = Some(convert_content(name, &val, error)?);
    }
    if let Some(val) = value.object_member("textFitWidth") {
        asset.text_fit_width = Some(convert_text_fit(name, "textFitWidth", &val, error)?);
    }
    if let Some(val) = value.object_member("textFitHeight") {
        asset.text_fit_height = Some(convert_text_fit(name, "textFitHeight", &val, error)?);
    }

    Some(asset)
}

fn convert_stretches(name: &str, prop: &str, value: &Convertible<'_>, error: &mut Error) -> Option<ImageStretches> {
    if !value.is_array() {
        error.message = format!("svg asset '{name}' {prop} must be an array");
        return None;
    }
    let mut out = ImageStretches::with_capacity(value.array_length());
    for i in 0..value.array_length() {
        let pair = value.array_member(i);
        if !pair.is_array() || pair.array_length() != 2 {
            error.message = format!("svg asset '{name}' {prop} entries must be two-number arrays");
            return None;
        }
        let Some(start) = pair.array_member(0).to_number().filter(|v| v.is_finite()) else {
            error.message = format!("svg asset '{name}' {prop} entries must be numbers");
            return None;
        };
        let Some(end) = pair.array_member(1).to_number().filter(|v| v.is_finite()) else {
            error.message = format!("svg asset '{name}' {prop} entries must be numbers");
            return None;
        };
        out.push((start, end));
    }
    Some(out)
}

fn convert_content(name: &str, value: &Convertible<'_>, error: &mut Error) -> Option<ImageContent> {
    if !value.is_array() || value.array_length() != 4 {
        error.message = format!("svg asset '{name}' content must be an array of four numbers");
        return None;
    }
    let num = |i| value.array_member(i).to_number().filter(|v| v.is_finite());
    let (Some(left), Some(top), Some(right), Some(bottom)) = (num(0), num(1), num(2), num(3)) else {
        error.message = format!("svg asset '{name}' content entries must be numbers");
        return None;
    };
    Some(ImageContent { left, top, right, bottom })
}

fn convert_text_fit(name: &str, prop: &str, value: &Convertible<'_>, error: &mut Error) -> Option<TextFit> {
    let Some(text) = value.to_string() else {
        error.message = format!("svg asset '{name}' {prop} must be a string");
        return None;
    };
    match text.as_str() {
        "stretchOrShrink" => Some(TextFit::StretchOrShrink),
        "stretchOnly" => Some(TextFit::StretchOnly),
        "proportional" => Some(TextFit::Proportional),
        _ => {
            error.message = format!("svg asset '{name}' {prop} has invalid value '{text}'");
            None
        }
    }
}
