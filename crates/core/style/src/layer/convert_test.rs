use std::time::Duration;

use super::*;
use crate::feature::Value;
use crate::layers::{Background, Symbol};
use crate::property::evaluation::PropertyEvaluationParameters;
use crate::property::value::PropertyValue;
use crate::tests::util::{parse_json, style_of};
use crate::types::SymbolHeightAnchorType;

fn convert(json: &str) -> Result<Layer, String> {
    let mut error = Error::default();
    convert_layer(&StyleRegistry::with_builtins(), &Convertible::from(&parse_json(json)), &mut error)
        .ok_or(error.message)
}

/// `json`, a symbol layer on the source `s` with the layout members `layout`.
fn symbol(layout: &str) -> String {
    format!(r#"{{"id": "symbol", "type": "symbol", "source": "s", "layout": {{{layout}}}}}"#)
}

fn keys(value: &Value) -> Vec<&str> {
    let Value::Object(object) = value else { panic!("{value:?} isn't an object") };
    let mut keys: Vec<_> = object.keys().map(String::as_str).collect();
    keys.sort_unstable();
    keys
}

/// The collision groups property of a symbol layer that sets `groups` in its layout.
fn collision_groups(groups: &str) -> PropertyValue<Vec<String>> {
    let json = symbol(&format!(r#""org.maplibre.mlnrs:symbol-collision-groups": {groups}"#));
    let mut error = Error::default();
    let layer =
        convert_layer(&StyleRegistry::experimental_builtins(), &Convertible::from(&parse_json(&json)), &mut error)
            .unwrap();
    layer.style().collision_groups().unwrap().clone()
}

#[test]
fn a_symbol_layer_is_in_the_collision_groups_its_layout_names() {
    assert_eq!(convert(&symbol("")).unwrap().style().collision_groups(), Some(&PropertyValue::Undefined));
    assert_eq!(
        collision_groups(r#"["pins", "labels"]"#),
        PropertyValue::Constant(vec!["pins".to_owned(), "labels".to_owned()])
    );
    assert_eq!(collision_groups("[]"), PropertyValue::Constant(Vec::new()));
    assert_eq!(collision_groups(r#"["literal", ["pins"]]"#), PropertyValue::Constant(vec!["pins".to_owned()]));

    assert!(
        collision_groups(r#"["step", ["zoom"], ["literal", ["pins"]], 10, ["literal", ["default"]]]"#).is_expression()
    );
    assert!(collision_groups(r#"["global-state", "groups"]"#).is_expression());

    for invalid_value in [r#""pins""#, r#"["get", "groups"]"#] {
        let invalid = parse_json(&symbol(&format!(r#""org.maplibre.mlnrs:symbol-collision-groups": {invalid_value}"#)));
        assert!(
            convert_layer(&StyleRegistry::experimental_builtins(), &Convertible::from(&invalid), &mut Error::default())
                .is_none(),
            "{invalid_value}"
        );
    }
}

#[test]
fn a_layer_reads_its_root_members_and_transitions() {
    let layer = convert(
        r#"{"type": "symbol", "id": "symbol", "source": "composite", "source-layer": "landmarks",
            "filter": ["has", "monuments"], "minzoom": 12, "maxzoom": 18}"#,
    )
    .unwrap();
    assert_eq!(
        ("symbol", "composite", "landmarks", 12.0, 18.0),
        (layer.id(), layer.source_id(), layer.source_layer(), layer.min_zoom(), layer.max_zoom())
    );
    assert_eq!(crate::conversion::value_to_json(&layer.filter().serialize()), parse_json(r#"["has", "monuments"]"#));

    let background = convert(
        r#"{"type": "background", "id": "background",
            "paint": {"background-color-transition": {"duration": 400, "delay": 500}}}"#,
    )
    .unwrap();
    let options = style_of::<Background>(&background).paint.background_color.options;
    assert_eq!((Some(Duration::from_millis(400)), Some(Duration::from_millis(500))), (options.duration, options.delay));
}

/// A layer serializes the members it sets and no defaults, to JSON that
/// converts back to the same layer.
#[test]
fn a_layer_serializes_only_the_members_it_sets() {
    let background = convert(r#"{"type": "background", "id": "background"}"#).unwrap();
    assert_eq!(["id", "type"], *keys(&background.serialize()));

    let layer = convert(
        r#"{"type": "symbol", "id": "symbol", "source": "composite", "source-layer": "landmarks",
            "filter": ["has", "monuments"], "minzoom": 12, "maxzoom": 18,
            "layout": {
                "visibility": "none",
                "text-field": ["format", "Hello", ["image", ["get", "world"]], "Example",
                               {"text-color": "rgba(128, 255, 39, 1)"}],
                "icon-image": ["image", ["get", "landmark_image"]],
                "text-size": 24
            },
            "paint": {"text-color": "turquoise", "text-color-transition": {"duration": 300, "delay": 100}}}"#,
    )
    .unwrap();
    let serialized = layer.serialize();
    assert_eq!(
        ["filter", "id", "layout", "maxzoom", "minzoom", "paint", "source", "source-layer", "type"],
        *keys(&serialized)
    );
    let Value::Object(object) = &serialized else { unreachable!() };
    assert_eq!(["icon-image", "text-field", "text-size", "visibility"], *keys(&object["layout"]));
    assert_eq!(["text-color", "text-color-transition"], *keys(&object["paint"]));

    let again = convert(&crate::conversion::value_to_json(&serialized).to_string()).unwrap();
    assert_eq!(serialized, again.serialize());
}

#[test]
fn set_property_changes_the_root_members() {
    let mut layer = convert(r#"{"type": "symbol", "id": "symbol", "source": "composite"}"#).unwrap();
    for (name, json) in
        [("source", r#""composite_2""#), ("source-layer", r#""poi""#), ("minzoom", "1"), ("maxzoom", "22")]
    {
        assert!(layer.set_property(name, &Convertible::from(&parse_json(json)), None).is_none(), "{name}");
    }
    assert_eq!(
        ("composite_2", "poi", 1.0, 22.0),
        (layer.source_id(), layer.source_layer(), layer.min_zoom(), layer.max_zoom())
    );
}

#[test]
fn an_invalid_layer_is_refused_with_a_reason() {
    for (json, error) in [
        ("[]".to_owned(), "layer must be an object"),
        (r#"{"type": "background"}"#.to_owned(), "layer must have an id"),
        (r#"{"id": 1, "type": "background"}"#.to_owned(), "layer id must be a string"),
        (r#"{"id": "a"}"#.to_owned(), "layer must have a type"),
        (r#"{"id": "a", "type": "background", "layout": 1}"#.to_owned(), "layer 'a': layout must be an object"),
        (r#"{"id": "a", "type": "background", "paint": 1}"#.to_owned(), "layer 'a': paint must be an object"),
        // An array that isn't an expression, such as an array of sections.
        (symbol(r#""text-field": [["foo"]]"#), "value must be a string"),
        (symbol(r#""text-field": [["foo", {"font-scale": 2}], [["image", "bar"]]]"#), "value must be a string"),
        (symbol(r#""text-field": [1]"#), "value must be a string"),
        (symbol(r#""icon-image": [["foo"]]"#), "value must be a string"),
        // `viewport-glyph` is a value of `text-rotation-alignment` only.
        (symbol(r#""text-pitch-alignment": "viewport-glyph""#), "value must be a valid enumeration value"),
        (symbol(r#""icon-rotation-alignment": "viewport-glyph""#), "value must be a valid enumeration value"),
        (symbol(r#""icon-pitch-alignment": "viewport-glyph""#), "value must be a valid enumeration value"),
        (symbol(r#""symbol-height-anchor": "sky""#), "value must be a valid enumeration value"),
        // Properties placed in the wrong scope are rejected.
        (symbol(r#""text-color": "red""#), "layer 'symbol' doesn't support property 'text-color'"),
        (
            symbol(r#""text-color-transition": {"duration": 100}"#),
            "layer 'symbol' doesn't support property 'text-color-transition'",
        ),
        (symbol(r#""minzoom": 5"#), "layer 'symbol' doesn't support property 'minzoom'"),
        (
            r#"{"id": "symbol", "type": "symbol", "source": "s", "paint": {"text-size": 12}}"#.to_owned(),
            "layer 'symbol' doesn't support property 'text-size'",
        ),
        (
            r#"{"id": "symbol", "type": "symbol", "source": "s", "paint": {"visibility": "none"}}"#.to_owned(),
            "layer 'symbol' doesn't support property 'visibility'",
        ),
        (
            r#"{"id": "symbol", "type": "symbol", "source": "s", "paint": {"minzoom": 5}}"#.to_owned(),
            "layer 'symbol' doesn't support property 'minzoom'",
        ),
    ] {
        assert_eq!(Err(error.to_owned()), convert(&json).map(|_| ()), "{json}");
    }
    assert!(convert(&symbol(r#""text-rotation-alignment": "viewport-glyph""#)).is_ok());
}

/// `symbol-height-anchor` takes a constant or a zoom expression, and is
/// `ground` where a layer leaves it out.
#[test]
fn symbol_height_anchor_defaults_to_the_ground() {
    let evaluate = |layout: &str, zoom: f64| {
        let layer = convert(&symbol(layout)).unwrap();
        *style_of::<Symbol>(&layer)
            .layout
            .evaluate(&PropertyEvaluationParameters::new(zoom))
            .symbol_height_anchor
            .uniform()
    };
    let step = r#""symbol-height-anchor": ["step", ["zoom"], "ground", 12, "absolute"]"#;
    for (layout, zoom, expected) in [
        ("", 10.0, SymbolHeightAnchorType::Ground),
        (r#""symbol-height-anchor": "absolute""#, 10.0, SymbolHeightAnchorType::Absolute),
        (step, 10.0, SymbolHeightAnchorType::Ground),
        (step, 13.0, SymbolHeightAnchorType::Absolute),
    ] {
        assert_eq!(expected, evaluate(layout, zoom), "{layout} at {zoom}");
    }
}

#[test]
fn dynamic_text_override_colors_parse_and_require_experimental_style() {
    use crate::property::value::StyleValue as _;
    let json = r##"{
        "id": "shields",
        "type": "symbol",
        "source": "s",
        "paint": {
            "org.maplibre.mlnrs:text-override-colors": {
                "2": ["get", "cap"],
                "0": "#112233"
            },
            "org.maplibre.mlnrs:text-override-colors-transition": { "duration": 250 }
        }
    }"##;
    // Blocked without experimental style.
    assert!(convert(json).is_err());

    let mut error = Error::default();
    let layer =
        convert_layer(&StyleRegistry::experimental_builtins(), &Convertible::from(&parse_json(json)), &mut error)
            .unwrap();
    let paint = &style_of::<Symbol>(&layer).paint;
    assert_eq!(paint.text_override_color_indices.value, PropertyValue::Constant([0.0, 2.0, -1.0, -1.0]));
    assert!(paint.text_override_color_0.value.is_constant());
    assert!(paint.text_override_color_1.value.is_data_driven());
    assert_eq!(paint.text_override_color_0.options.duration, Some(Duration::from_millis(250)));
    assert_eq!(paint.text_override_color_1.options.duration, Some(Duration::from_millis(250)));

    // Index 65535 and > 4 overrides are rejected.
    for bad in [
        r##"{"65535": "#ff0000"}"##,
        r##"{"0": "#111", "1": "#222", "2": "#333", "3": "#444", "4": "#555"}"##,
        r##"{"not-a-number": "#111"}"##,
    ] {
        let bad_json = format!(
            r#"{{"id":"s","type":"symbol","source":"src","paint":{{"org.maplibre.mlnrs:text-override-colors":{bad}}}}}"#
        );
        assert!(
            convert_layer(
                &StyleRegistry::experimental_builtins(),
                &Convertible::from(&parse_json(&bad_json)),
                &mut Error::default(),
            )
            .is_none(),
            "{bad}"
        );
    }
}

#[test]
fn text_font_variation_and_feature_settings_parse_and_require_experimental_style() {
    let json = r#"{
        "id": "labels",
        "type": "symbol",
        "source": "s",
        "layout": {
            "org.maplibre.mlnrs:text-font-variation-settings": {
                "wght": ["get", "weight"],
                "FILL": 1
            },
            "org.maplibre.mlnrs:text-font-feature-settings": {
                "liga": 0,
                "fwid": ["case", ["get", "wide"], 1, 0]
            }
        }
    }"#;
    // Blocked without experimental style.
    assert!(convert(json).is_err());

    let mut error = Error::default();
    let layer =
        convert_layer(&StyleRegistry::experimental_builtins(), &Convertible::from(&parse_json(json)), &mut error)
            .unwrap();
    let layout = &style_of::<Symbol>(&layer).layout;
    assert!(layout.text_font_variation_settings.is_data_driven());
    assert_eq!(layout.text_font_variation_settings.get("FILL"), Some(&PropertyValue::Constant(1.0)));
    assert!(layout.text_font_variation_settings.get("wght").is_some_and(PropertyValue::is_expression));
    assert!(layout.text_font_feature_settings.is_data_driven());
    assert_eq!(layout.text_font_feature_settings.get("liga"), Some(&PropertyValue::Constant(0.0)));
    assert!(layout.text_font_feature_settings.get("fwid").is_some_and(PropertyValue::is_expression));

    // Non-4-char tags and non-object values are rejected.
    for (prop, bad) in [
        ("org.maplibre.mlnrs:text-font-variation-settings", r#"{"weight": 700}"#),
        ("org.maplibre.mlnrs:text-font-variation-settings", r"700"),
        ("org.maplibre.mlnrs:text-font-feature-settings", r#"{"ab": 1}"#),
        ("org.maplibre.mlnrs:text-font-feature-settings", r#"{"tnum": "on"}"#),
    ] {
        let bad_json = format!(r#"{{"id":"s","type":"symbol","source":"src","layout":{{"{prop}":{bad}}}}}"#);
        assert!(
            convert_layer(
                &StyleRegistry::experimental_builtins(),
                &Convertible::from(&parse_json(&bad_json)),
                &mut Error::default(),
            )
            .is_none(),
            "{prop}: {bad}"
        );
    }
}

#[test]
fn format_section_font_overrides_parse_and_require_experimental_style() {
    use crate::color::Color;
    use crate::expression::{EvaluationContext, Formatted};
    use crate::font_face::FontVariation;
    use crate::layers::symbol_layer::SymbolLayerPaintPropertyOverrides;

    let json = r##"{
        "id": "labels",
        "type": "symbol",
        "source": "s",
        "layout": {
            "text-field": [
                "format",
                "plain",
                {},
                "styled",
                {
                    "org.maplibre.mlnrs:text-font-variation-settings": {
                        "wght": 750,
                        "FILL": 1
                    },
                    "org.maplibre.mlnrs:text-font-feature-settings": {
                        "liga": 0,
                        "fwid": 1
                    },
                    "org.maplibre.mlnrs:text-override-colors": {
                        "2": "#112233",
                        "0": "#ff0000"
                    }
                }
            ]
        }
    }"##;
    // Blocked without experimental style.
    assert!(convert(json).is_err());

    let mut error = Error::default();
    let layer =
        convert_layer(&StyleRegistry::experimental_builtins(), &Convertible::from(&parse_json(json)), &mut error)
            .unwrap();
    let text_field = &style_of::<Symbol>(&layer).layout.text_field;
    assert!(SymbolLayerPaintPropertyOverrides::has_experimental_format_options(text_field));
    assert!(SymbolLayerPaintPropertyOverrides::has_override_colors(text_field));
    assert!(SymbolLayerPaintPropertyOverrides::has_overrides(text_field));
    assert!(!SymbolLayerPaintPropertyOverrides::has_text_color_overrides(text_field));
    assert_eq!(SymbolLayerPaintPropertyOverrides::override_color_indices(text_field), vec![0, 2]);

    let formatted = match text_field {
        PropertyValue::Constant(f) => f.clone(),
        PropertyValue::Expression(expr) => expr.evaluate(&EvaluationContext::default(), Formatted::default()),
        PropertyValue::Undefined => panic!("expected formatted text-field"),
    };
    assert_eq!(formatted.sections.len(), 2);
    assert_eq!(formatted.sections[0].font_variations, Vec::new());
    assert_eq!(formatted.sections[0].font_features, Vec::new());
    assert_eq!(formatted.sections[0].override_colors, Vec::new());
    assert_eq!(
        formatted.sections[1].font_variations,
        vec![FontVariation::new(*b"FILL", 1.0).unwrap(), FontVariation::new(*b"wght", 750.0).unwrap()]
    );
    assert_eq!(formatted.sections[1].font_features, vec![(*b"fwid", 1), (*b"liga", 0)]);
    assert_eq!(formatted.sections[1].override_colors, vec![(0, Color::red()), (2, Color::parse("#112233").unwrap())]);

    // Invalid tags, indices, or types inside format section options are rejected.
    for bad_opts in [
        r#"{"org.maplibre.mlnrs:text-font-variation-settings": {"weight": 700}}"#,
        r#"{"org.maplibre.mlnrs:text-font-feature-settings": {"ab": 1}}"#,
        r##"{"org.maplibre.mlnrs:text-override-colors": {"65535": "#ff0000"}}"##,
        r##"{"org.maplibre.mlnrs:text-override-colors": {"0": "#111", "1": "#222", "2": "#333", "3": "#444", "4": "#555"}}"##,
    ] {
        let bad_json = format!(
            r#"{{"id":"s","type":"symbol","source":"src","layout":{{"text-field":["format","a",{bad_opts}]}}}}"#
        );
        assert!(
            convert_layer(
                &StyleRegistry::experimental_builtins(),
                &Convertible::from(&parse_json(&bad_json)),
                &mut Error::default(),
            )
            .is_none(),
            "{bad_opts}"
        );
    }
}
