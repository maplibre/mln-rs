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

/// A minimal font with monochrome `'M'`, `COLRv0` red/blue `'V'` (outline-less
/// base), and `COLRv1` yellow-to-cyan linear-gradient `'G'`.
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
        let _requests = serve(&map.context, |resource| match resource.url.as_str() {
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
}
