//! The fallback font faces of a map's options, which shape text that the
//! style has no glyphs for, and the language they shape it in.

use std::sync::Arc;

use mln_rs::MapOptions;
use mln_rs::mln_engine::storage::Response;
use mln_rs::mln_engine::text::glyph::FontFace;

use crate::support::{StillMap, StillOptions, not_found, serve};

/// A font of Khmer, with the glyphs of "ខ្មែរ".
const KHMER_FONT: &[u8] = include_bytes!("../crates/core/engine/tests/fixtures/khmer.ttf");

/// A style without glyph PBFs that draws "ខ្មែរ".
const KHMER_LABEL: &str = r#"{
    "version": 8,
    "sources": {"point": {"type": "geojson", "data": {"type": "Point", "coordinates": [0, 0]}}},
    "layers": [{"id": "label", "type": "symbol", "source": "point",
                "layout": {"text-field": "ខ្មែរ", "text-font": ["Any Font"], "text-size": 48}}]
}"#;

/// A font with "б" and the form it draws for Serbian.
const SERBIAN_FORMS: &[u8] = include_bytes!("../crates/core/engine/tests/fixtures/serbian-forms.ttf");

/// A minimal font with monochrome `'M'`, `COLRv0` `'V'` (outline-less base,
/// `CPAL` v1 light red/blue & dark magenta/teal palettes), `COLRv1` linear-
/// gradient `'G'`, foreground `'F'`, foreground between red and blue layers
/// `'X'`, overlapping foregrounds `'Y'` and a foreground-to-blue gradient `'Z'`.
const COLR_MVG: &[u8] = include_bytes!("../crates/core/engine/tests/fixtures/colr-mvg.ttf");

/// A map whose one fallback font face is a Khmer font loads it and draws a
/// Khmer label with it, in a style without glyph PBFs, on a map that draws
/// nothing from the system's fonts.
#[test]
fn a_maps_fallback_font_face_shapes_its_text() {
    let mut map = StillMap::new(StillOptions {
        map: MapOptions {
            fallback_font_faces: Some(r#"[{"url": "fonts/khmer.ttf", "unicode-range": ["U+1780-17FF"]}]"#.to_owned()),
            system_fonts: false,
            local_ideographs: false,
            ..MapOptions::default()
        },
        ..StillOptions::default()
    });
    let requests = serve(&map.context, |resource| match resource.url.as_str() {
        "fonts/khmer.ttf" => Response::ok(Arc::new(KHMER_FONT.to_vec())),
        _ => not_found(),
    });
    map.load_json(KHMER_LABEL);
    let image = map.render();
    assert!(requests.all().iter().any(|(_, url)| url == "fonts/khmer.ttf"), "the map loads its fallback font face");
    let text = image.data.as_chunks::<4>().0.iter().filter(|pixel| pixel[3] > 200).count();
    assert!(text > 0, "the label draws");
}

/// A map draws text with an in-memory font, without requesting its URL.
#[test]
fn a_fallback_font_face_in_memory_shapes_a_maps_text() {
    let mut map = StillMap::new(StillOptions {
        map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
        ..StillOptions::default()
    });
    let requests = serve(&map.context, |_| not_found());
    let khmer = FontFace::fallback("khmer", vec![(0x1780, 0x17FF)]).with_data(KHMER_FONT.to_vec().into());
    map.map.set_fallback_font_face_list(vec![khmer]);
    map.load_json(KHMER_LABEL);
    let image = map.render();
    assert_eq!(requests.all(), []);
    assert!(image.data.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 200), "the label draws");
}

/// A map draws its text in the forms its fonts have for the map's text
/// language.
#[test]
fn a_map_draws_its_text_languages_forms() {
    let render = |text_language: Option<&str>| {
        let mut map = StillMap::new(StillOptions {
            map: MapOptions {
                fallback_font_faces: Some(r#"[{"url": "fonts/serbian.ttf"}]"#.to_owned()),
                system_fonts: false,
                local_ideographs: false,
                text_language: text_language.map(str::to_owned),
                ..MapOptions::default()
            },
            ..StillOptions::default()
        });
        let _requests = serve(&map.context, move |resource| match resource.url.as_str() {
            "fonts/serbian.ttf" => Response::ok(Arc::new(SERBIAN_FORMS.to_vec())),
            _ => not_found(),
        });
        map.load_json(
            r#"{
            "version": 8,
            "sources": {"point": {"type": "geojson", "data": {"type": "Point", "coordinates": [0, 0]}}},
            "layers": [{"id": "label", "type": "symbol", "source": "point",
                        "layout": {"text-field": "б", "text-font": ["Any Font"], "text-size": 48}}]
        }"#,
        );
        map.render().data
    };
    let [default, russian, serbian] = [None, Some("ru"), Some("sr")].map(render);
    assert!(default.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 200), "the label draws");
    assert_eq!(russian, default, "Russian draws the font's default form");
    assert_ne!(serbian, default, "Serbian draws its own form");
}

/// A map renders `COLRv0` and `COLRv1` color glyphs inline alongside monochrome SDF
/// glyphs from the same font face, preserving each glyph's palette/gradient
/// colors and respecting `text-opacity` even when `text-color` is transparent.
#[test]
fn a_font_face_renders_colr_v0_and_v1_color_glyphs_inline_with_monochrome_text() {
    let render = |text_color: &str, halo_color: &str, halo_width: f32, icon_opacity: f32, text_opacity: f32| {
        let mut map = StillMap::new(StillOptions {
            map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
            ..StillOptions::default()
        });
        let _requests = serve(&map.context, |_| not_found());
        let face = FontFace::new("ColrTest", "colr-test", vec![(0x0041, 0x005A)]).with_data(COLR_MVG.to_vec().into());
        map.map.set_fallback_font_face_list(vec![face]);
        map.load_json(&format!(
            r##"{{
                "version": 8,
                "sources": {{"point": {{"type": "geojson", "data": {{"type": "Point", "coordinates": [0, 0]}}}}}},
                "layers": [
                    {{"id": "bg", "type": "background", "paint": {{"background-color": "#000000"}}}},
                    {{"id": "label", "type": "symbol", "source": "point",
                      "layout": {{"text-field": "MVG", "text-font": ["ColrTest"], "text-size": 40}},
                      "paint": {{
                          "text-color": "{text_color}",
                          "text-halo-color": "{halo_color}",
                          "text-halo-width": {halo_width},
                          "icon-opacity": {icon_opacity},
                          "text-opacity": {text_opacity}
                      }}}}
                ]
            }}"##
        ));
        map.render()
    };

    let full = render("#00ff00", "#ffffff", 2.0, 1.0, 1.0);
    let pixels = full.data.as_chunks::<4>().0;
    let has_green = pixels.iter().any(|&[r, g, b, _]| g > 200 && r < 40 && b < 40);
    let has_red = pixels.iter().any(|&[r, g, b, _]| r > 200 && g < 40 && b < 40);
    let has_blue = pixels.iter().any(|&[r, g, b, _]| b > 200 && r < 40 && g < 40);
    let has_yellow = pixels.iter().any(|&[r, g, b, _]| r > 180 && g > 180 && b < 60);
    let has_cyan = pixels.iter().any(|&[r, g, b, _]| g > 180 && b > 180 && r < 60);
    assert!(has_green, "monochrome 'M' draws in text-color green");
    assert!(has_red && has_blue, "COLRv0 'V' draws both red and blue layers");
    assert!(has_yellow && has_cyan, "COLRv1 'G' draws both yellow and cyan gradient ends");

    // Color glyphs still render when text-color is transparent, halo is disabled,
    // and icon-opacity is 0 (exercising RenderSymbolLayer::evaluate's early gate).
    let transparent_text = render("rgba(0, 0, 0, 0)", "rgba(0, 0, 0, 0)", 0.0, 0.0, 1.0);
    let t_pixels = transparent_text.data.as_chunks::<4>().0;
    assert!(
        t_pixels.iter().any(|&[r, g, b, _]| r > 200 && g < 40 && b < 40),
        "COLRv0 renders with transparent text-color and no halo/icons"
    );
    assert!(
        t_pixels.iter().any(|&[r, g, b, _]| b > 200 && r < 40 && g < 40),
        "COLRv0 blue renders with transparent text-color and no halo/icons"
    );

    let half_opacity = render("#00ff00", "#ffffff", 2.0, 1.0, 0.5);
    let max_red_full = pixels.iter().filter(|&&[r, g, b, _]| r > g && r > b).map(|p| p[0]).max().unwrap_or(0);
    let max_red_half = half_opacity
        .data
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|&&[r, g, b, _]| r > g && r > b)
        .map(|p| p[0])
        .max()
        .unwrap_or(0);
    assert!(
        max_red_half > 80 && max_red_half < max_red_full - 60,
        "text-opacity scales color glyphs: full={max_red_full}, half={max_red_half}"
    );

    // A transparent monochrome-only text layer (no halo, no icons, no color
    // glyphs) draws nothing and must NOT be returned by query_rendered_features,
    // whereas the same layer with a fixed-palette COLR glyph draws and IS queried.
    let query_opts =
        mln_engine::query::RenderedQueryOptions { layer_ids: Some(vec!["label".to_owned()]), ..Default::default() };
    let query_with_text = |text: &str| {
        let mut qmap = StillMap::new(StillOptions {
            map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
            ..StillOptions::default()
        });
        let _requests = serve(&qmap.context, |_| not_found());
        let face = FontFace::new("ColrTest", "colr-test", vec![(0x0041, 0x005A)]).with_data(COLR_MVG.to_vec().into());
        qmap.map.set_fallback_font_face_list(vec![face]);
        qmap.load_json(&format!(
            r##"{{
                "version": 8,
                "sources": {{"point": {{"type": "geojson", "data": {{"type": "Point", "coordinates": [0, 0]}}}}}},
                "layers": [
                    {{"id": "bg", "type": "background", "paint": {{"background-color": "#000000"}}}},
                    {{"id": "label", "type": "symbol", "source": "point",
                      "layout": {{"text-field": "{text}", "text-font": ["ColrTest"], "text-size": 40}},
                      "paint": {{
                          "text-color": "rgba(0, 0, 0, 0)",
                          "text-halo-color": "rgba(0, 0, 0, 0)",
                          "text-halo-width": 0,
                          "icon-opacity": 0,
                          "text-opacity": 1
                      }}}}
                ]
            }}"##
        ));
        let rendered = qmap.render();
        qmap.query_point(f64::from(rendered.size.width) * 0.5, f64::from(rendered.size.height) * 0.5, &query_opts)
    };
    assert!(
        query_with_text("M").is_empty(),
        "transparent monochrome-only label emits no draws and must not match query_rendered_features"
    );
    assert!(
        query_with_text("F").is_empty(),
        "transparent pure-0xFFFF label tints to transparent and must not match query_rendered_features"
    );
    assert_eq!(
        query_with_text("V").len(),
        1,
        "transparent text-color label with fixed-palette COLR glyph draws and matches query_rendered_features"
    );
}

/// Style `font-faces` select `CPAL` v1 light/dark palettes and apply
/// `palette-overrides` per feature via data-driven `text-font`, while `0xFFFF`
/// foreground glyphs inherit data-driven and `format`-section `text-color`s.
#[test]
fn font_faces_support_dynamic_cpal_palettes_overrides_and_foreground_tinting() {
    let mut builder = mln_engine::RegistryBuilder::new();
    mln_builtins::register_builtins(&mut builder).unwrap();
    builder.enable_experimental_style();
    let mut map = StillMap::new(StillOptions {
        registry: Some(builder.build()),
        pixel_ratio: 2.0,
        map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
        ..StillOptions::default()
    });
    let _requests = serve(&map.context, move |resource| match resource.url.as_str() {
        "fonts/colr.ttf" => Response::ok(Arc::new(COLR_MVG.to_vec())),
        _ => not_found(),
    });
    map.load_json(
        r##"{
            "version": 8,
            "font-faces": {
                "ColrDark": [{ "url": "fonts/colr.ttf", "org.maplibre.mlnrs:palette": "dark" }],
                "ColrCustom": [{
                    "url": "fonts/colr.ttf",
                    "org.maplibre.mlnrs:palette": "light",
                    "org.maplibre.mlnrs:palette-overrides": { "0": "#ff8800" }
                }]
            },
            "sources": {
                "pts": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            { "type": "Feature", "properties": { "kind": "dark" }, "geometry": { "type": "Point", "coordinates": [-20, 0] } },
                            { "type": "Feature", "properties": { "kind": "custom" }, "geometry": { "type": "Point", "coordinates": [20, 0] } }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#000000" } },
                {
                    "id": "labels",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": [
                            "case",
                            ["==", ["get", "kind"], "dark"],
                            "VF",
                            ["format", "V", {}, "F", { "text-color": "#00ff44" }]
                        ],
                        "text-font": [
                            "match", ["get", "kind"],
                            "dark", ["literal", ["ColrDark"]],
                            ["literal", ["ColrCustom"]]
                        ],
                        "text-size": 56,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": "#4466ff"
                    }
                }
            ]
        }"##,
    );
    let img = map.render();
    let pixels = img.data.as_chunks::<4>().0;
    // Feature 1 ("ColrDark"): 'V' uses dark palette (magenta + teal) and 'F' tints 0xFFFF to layer text-color (#4466ff).
    let has_magenta = pixels.iter().any(|&[r, g, b, _]| r > 200 && g < 40 && b > 200);
    let has_teal = pixels.iter().any(|&[r, g, b, _]| r < 40 && g > 180 && b > 140);
    let has_fg_blue = pixels.iter().any(|&[r, g, b, _]| (45..=95).contains(&r) && (80..=130).contains(&g) && b > 220);
    // Feature 2 ("ColrCustom"): 'V' overrides entry 0 to orange (#ff8800), and 'F' tints 0xFFFF to format section #00ff44.
    let has_orange = pixels.iter().any(|&[r, g, b, _]| r > 220 && (110..=165).contains(&g) && b < 40);
    let has_fg_green = pixels.iter().any(|&[r, g, b, _]| r < 40 && g > 220 && (45..=95).contains(&b));
    assert!(has_magenta && has_teal, "dark CPAL v1 palette renders magenta and teal");
    assert!(has_fg_blue, "0xFFFF glyph inherits feature text-color (#4466ff)");
    assert!(has_orange, "palette-overrides recolors entry 0 to orange (#ff8800)");
    assert!(has_fg_green, "0xFFFF glyph inherits format-section text-color (#00ff44)");
}

#[test]
fn changing_text_color_preserves_the_paint_order_inside_color_glyphs() {
    let mut map = StillMap::still();
    let _requests = serve(&map.context, |_| Response::ok(Arc::new(COLR_MVG.to_vec())));
    map.load_json(
        r#"{
        "version": 8,
        "font-faces": { "Test": "font.ttf" },
        "sources": {"p": {"type": "geojson", "data": {"type": "Point", "coordinates": [0,0]}}},
        "layers": [{
            "id": "label", "type": "symbol", "source": "p",
            "layout": {"text-field": "XYZ", "text-font": ["Test"], "text-size": 60},
            "paint": {"text-color": "rgba(0,255,0,0.5)"}
        }]
    }"#,
    );
    let image = map.render();
    let pixel = |x, y| crate::support::pixel(&image, x, y);
    // Half green over red in linear light, then opaque blue on the lower half.
    let [r, g, b, a] = pixel(68, 114);
    assert!((186..=189).contains(&r) && (186..=189).contains(&g), "{r} {g}");
    assert_eq!([b, a], [0, 255]);
    assert_eq!(pixel(68, 146), [0, 0, 255, 255]);
    // Two half-opaque green fills give 75% coverage.
    let [r, g, b, a] = pixel(128, 128);
    assert_eq!([r, b], [0, 0]);
    assert!((190..=192).contains(&a) && g == a, "{g} {a}");
    // At the midpoint the two stops contribute 25% green and 50% blue.
    let [r, g, b, a] = pixel(188, 128);
    assert_eq!(r, 0);
    assert!((112..=121).contains(&g) && (157..=165).contains(&b) && (189..=196).contains(&a), "{g} {b} {a}");

    map.map.edit_style(|style| style.set_layer_property_json("label", "text-color", r#""transparent""#)).unwrap();
    let image = map.render();
    assert_eq!(crate::support::pixel(&image, 68, 114), [255, 0, 0, 255]);
    assert_eq!(crate::support::pixel(&image, 68, 146), [0, 0, 255, 255]);
    assert_eq!(crate::support::pixel(&image, 128, 128), [0; 4]);
    let [r, g, b, a] = crate::support::pixel(&image, 188, 128);
    assert_eq!([r, g], [0, 0]);
    assert!((125..=133).contains(&a) && b == a, "{b} {a}");
}

/// `0xFFFF` foreground-tinted glyphs resolve per drawing layer when two
/// plain-text symbol layers have identical layout and different constant
/// `text-color`, update on paint-only `set_paint_property` edits, and respond
/// to `feature-state` changes.
#[test]
fn colr_foreground_glyphs_resolve_per_layer_and_update_on_paint_and_feature_state_changes() {
    use mln_style::feature::{FeatureState, Identifier, Value};

    let mut map = StillMap::new(StillOptions {
        pixel_ratio: 1.0,
        map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
        ..StillOptions::default()
    });
    let _requests = serve(&map.context, move |resource| match resource.url.as_str() {
        "fonts/colr.ttf" => Response::ok(Arc::new(COLR_MVG.to_vec())),
        _ => not_found(),
    });

    // 1. Two plain-text symbol layers with identical layout and different
    //    constant `text-color` under default collision settings (no
    //    `text-allow-overlap` / `text-ignore-placement`): they must still share
    //    placement so the translucent top layer blends over the bottom layer
    //    instead of suppressing it, while each layer renders its own 0xFFFF tint.
    map.load_json(
        r##"{
            "version": 8,
            "font-faces": { "Colr": "fonts/colr.ttf" },
            "sources": {
                "pts": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            { "type": "Feature", "id": 1, "properties": {}, "geometry": { "type": "Point", "coordinates": [0, 0] } }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#000000" } },
                {
                    "id": "bottom-red",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": "F",
                        "text-font": ["Colr"],
                        "text-size": 64
                    },
                    "paint": { "text-color": "#ff0000" }
                },
                {
                    "id": "top-blue",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": "F",
                        "text-font": ["Colr"],
                        "text-size": 64
                    },
                    "paint": { "text-color": "#0000ff", "text-opacity": 0.5 }
                }
            ]
        }"##,
    );
    let img = map.render();
    let pixels = img.data.as_chunks::<4>().0;
    assert!(
        pixels.iter().any(|&[r, g, b, _]| r > 100 && b > 100 && g < 30),
        "identical-layout symbol layers must preserve shared placement and blend translucent blue 0xFFFF tint over red"
    );

    // 2. Paint-only edit on a plain-text symbol layer updates the 0xFFFF tint
    //    from blue to green (blended over red -> yellow-olive) without needing
    //    a layout property change.
    map.map
        .edit_style(|style| style.set_layer_property_json("top-blue", "text-color", r##""#00ff00""##))
        .expect("set text-color paint property");
    let edited = map.render();
    let edited_px = edited.data.as_chunks::<4>().0;
    assert!(
        edited_px.iter().any(|&[r, g, b, _]| r > 100 && g > 100 && b < 30),
        "paint-only text-color edit must re-tint 0xFFFF glyph to translucent green over red"
    );

    // 3. `feature-state`-driven `text-color` updates 0xFFFF glyphs when
    //    feature state is set and when it is removed.
    map.load_json(
        r##"{
            "version": 8,
            "font-faces": { "Colr": "fonts/colr.ttf" },
            "sources": {
                "pts": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            { "type": "Feature", "id": 1, "properties": {}, "geometry": { "type": "Point", "coordinates": [0, 0] } }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#000000" } },
                {
                    "id": "state-fg",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": "F",
                        "text-font": ["Colr"],
                        "text-size": 64,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": ["case", ["boolean", ["feature-state", "hover"], false], "#00ff00", "#ff0000"]
                    }
                }
            ]
        }"##,
    );
    let initial = map.render();
    assert!(
        initial.data.as_chunks::<4>().0.iter().any(|&[r, g, b, _]| r > 200 && g < 40 && b < 40),
        "default feature-state renders red 0xFFFF glyph"
    );

    let selector = mln_engine::FeatureStateSelector::feature("pts", Identifier::Uint(1));
    let mut hover = FeatureState::new();
    hover.insert("hover".to_owned(), Value::Bool(true));
    map.map.set_feature_state(&selector, hover).expect("set_feature_state");
    let hovered = map.render();
    assert!(
        hovered.data.as_chunks::<4>().0.iter().any(|&[r, g, b, _]| g > 200 && r < 40 && b < 40),
        "hover=true feature-state re-tints 0xFFFF glyph to green"
    );

    map.map.remove_feature_state(&selector).expect("remove_feature_state");
    let unhovered = map.render();
    assert!(
        unhovered.data.as_chunks::<4>().0.iter().any(|&[r, g, b, _]| r > 200 && g < 40 && b < 40),
        "removing feature-state restores red 0xFFFF glyph"
    );
}

/// A composite zoom+feature `text-color` expression evaluates `0xFFFF` color
/// glyphs at view zoom (interpolating between covering stops just like ordinary
/// text) rather than freezing at the tile's integer zoom.
#[test]
fn colr_foreground_composite_zoom_expression_interpolates_with_view_zoom() {
    use mln_rs::mln_engine::camera::CameraOptions;

    let mut map = StillMap::new(StillOptions {
        pixel_ratio: 1.0,
        map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
        ..StillOptions::default()
    });
    let _requests = serve(&map.context, move |resource| match resource.url.as_str() {
        "fonts/colr.ttf" => Response::ok(Arc::new(COLR_MVG.to_vec())),
        _ => not_found(),
    });
    map.load_json(
        r##"{
            "version": 8,
            "font-faces": { "Colr": "fonts/colr.ttf" },
            "sources": {
                "pts": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            {
                                "type": "Feature",
                                "properties": { "c0": "#ff0000", "c1": "#0000ff" },
                                "geometry": { "type": "Point", "coordinates": [0, 0] }
                            }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#000000" } },
                {
                    "id": "zoom-fg",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": "F",
                        "text-font": ["Colr"],
                        "text-size": 64,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": [
                            "interpolate", ["linear"], ["zoom"],
                            0, ["get", "c0"],
                            1, ["get", "c1"]
                        ]
                    }
                }
            ]
        }"##,
    );

    // At fractional view zoom 0.5 (tile z0), linear interpolation between red
    // and blue must render a purple midpoint rather than freezing at z0 red.
    map.map.jump_to(&CameraOptions { zoom: Some(0.5), ..CameraOptions::default() });
    let mid = map.render();
    let mid_px = mid.data.as_chunks::<4>().0;
    assert!(
        mid_px.iter().any(|&[r, g, b, _]| (95..=165).contains(&r) && (95..=165).contains(&b) && g < 30),
        "composite text-color at zoom 0.5 must interpolate 0xFFFF glyph to purple midpoint"
    );

    // Zooming to 1.0 updates the 0xFFFF glyph to blue.
    map.map.jump_to(&CameraOptions { zoom: Some(1.0), ..CameraOptions::default() });
    let z1 = map.render();
    let z1_px = z1.data.as_chunks::<4>().0;
    assert!(
        z1_px.iter().any(|&[r, g, b, _]| b > 200 && r < 40 && g < 40),
        "composite text-color at zoom 1.0 must update 0xFFFF glyph to blue"
    );

    // Non-monotonic stops (0: red, 1.5: blue, 3: red) on a z1 tile must match
    // ordinary text by evaluating at `[tile_zoom, tile_zoom + 1]` (both blue-
    // heavy purple at z1/z2) rather than covering stops `(0, 3)` (solid red).
    map.load_json(
        r##"{
            "version": 8,
            "font-faces": { "Colr": "fonts/colr.ttf" },
            "sources": {
                "pts": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            {
                                "type": "Feature",
                                "properties": { "c_end": "#ff0000", "c_mid": "#0000ff" },
                                "geometry": { "type": "Point", "coordinates": [0, 0] }
                            }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#000000" } },
                {
                    "id": "zoom-fg-3stop",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": "F",
                        "text-font": ["Colr"],
                        "text-size": 64,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": [
                            "interpolate", ["linear"], ["zoom"],
                            0, ["get", "c_end"],
                            1.5, ["get", "c_mid"],
                            3, ["get", "c_end"]
                        ]
                    }
                }
            ]
        }"##,
    );
    map.map.jump_to(&CameraOptions { zoom: Some(1.0), ..CameraOptions::default() });
    let three_stop = map.render();
    let three_stop_px = three_stop.data.as_chunks::<4>().0;
    assert!(
        three_stop_px.iter().any(|&[r, g, b, _]| b > 140 && r < 120 && g < 30),
        "3-stop red/blue/red composite text-color at z1 must evaluate at [1, 2] (blue-tinted), not covering stops (0, 3) solid red"
    );
}

/// Changing feature state while a tile's first layout is waiting on an async
/// font face restarts discovery with the new snapshot instead of failing the
/// resumed layout or installing a stale `0xFFFF` tint.
#[test]
fn colr_foreground_feature_state_change_during_first_layout_restarts_cleanly() {
    use mln_rs::mln_engine::map::{MapEvent, MapMode};
    use mln_rs::{DemandMode, ResourceRequest};
    use mln_style::feature::{FeatureState, Identifier, Value};
    use parking_lot::Mutex;

    let mut map = StillMap::new(StillOptions {
        mode: MapMode::Continuous,
        pixel_ratio: 1.0,
        map: MapOptions { system_fonts: false, local_ideographs: false, ..MapOptions::default() },
        ..StillOptions::default()
    });
    let held: Arc<Mutex<Vec<ResourceRequest>>> = Arc::new(Mutex::new(Vec::new()));
    let held_provider = Arc::clone(&held);
    let wake = map.waker();
    map.context.set_resource_provider(move |request: ResourceRequest| {
        if request.resource().url == "fonts/colr.ttf" {
            held_provider.lock().push(request);
            wake();
        } else {
            let _ = request.respond(not_found());
        }
    });

    map.load_json(
        r##"{
            "version": 8,
            "font-faces": { "Colr": "fonts/colr.ttf" },
            "sources": {
                "pts": {
                    "type": "geojson",
                    "data": {
                        "type": "FeatureCollection",
                        "features": [
                            { "type": "Feature", "id": 1, "properties": {}, "geometry": { "type": "Point", "coordinates": [0, 0] } }
                        ]
                    }
                }
            },
            "layers": [
                { "id": "bg", "type": "background", "paint": { "background-color": "#000000" } },
                {
                    "id": "state-fg",
                    "type": "symbol",
                    "source": "pts",
                    "layout": {
                        "text-field": "F",
                        "text-font": ["Colr"],
                        "text-size": 64,
                        "text-allow-overlap": true
                    },
                    "paint": {
                        "text-color": ["case", ["boolean", ["feature-state", "hover"], false], "#00ff00", "#ff0000"]
                    }
                }
            ]
        }"##,
    );

    // Pump frames until the first layout discovers the glyph dependency and
    // requests the font file (so the tile is in `Waiting` with no shown bucket).
    for _ in 0..32 {
        let _ = map.frame_with(DemandMode::Force);
        if !held.lock().is_empty() {
            break;
        }
        map.wait_wake();
    }
    assert!(!held.lock().is_empty(), "first layout must have requested fonts/colr.ttf");

    // Mutate feature state while the tile has no shown bucket and is waiting on
    // the font response, then release the font response and settle.
    let selector = mln_engine::FeatureStateSelector::feature("pts", Identifier::Uint(1));
    let mut hover = FeatureState::new();
    hover.insert("hover".to_owned(), Value::Bool(true));
    map.map.set_feature_state(&selector, hover).expect("set_feature_state");
    let _ = map.frame_with(DemandMode::Force);

    let pending: Vec<_> = held.lock().drain(..).collect();
    for request in pending {
        let _ = request.respond(Response::ok(Arc::new(COLR_MVG.to_vec())));
    }
    map.settle_forced();

    let errors: Vec<_> = map
        .events
        .iter()
        .filter_map(|e| match e {
            MapEvent::LoadingFailed(err) => Some(format!("{err:?}")),
            _ => None,
        })
        .collect();
    assert!(errors.is_empty(), "feature-state change during first layout must not fail: {errors:?}");

    let img = map.image();
    let pixels = img.data.as_chunks::<4>().0;
    assert!(
        pixels.iter().any(|&[r, g, b, _]| g > 200 && r < 40 && b < 40),
        "tile must settle with the updated green 0xFFFF tint instead of stale red"
    );
}
