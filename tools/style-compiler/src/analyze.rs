//! Static style analysis: parses a MapLibre style JSON with the real
//! `mln_style` parser and computes the exact [`StyleProfile`] of engine
//! subsystems, layer types, sub-layer features, source types, expression
//! operators, and zoom stops needed to render it.

use std::collections::BTreeSet;

use mln_style::Style;
use mln_style::expression::compiled::{ZoomCurveInfo, collect_expressions_during, extract_zoom_curve};
use mln_style::expression::{Dependency, Expr};
use mln_style::feature::Value as FeatureValue;
use mln_style::layers::{FillExtrusion, Symbol};
use mln_style::layer::LayerStyle;
use mln_style::property::value::PropertyValue;
use mln_style::sources::geojson::GeoJsonSourceType;
use mln_style::sources::tileset::{RasterDemSourceType, RasterSourceType, VectorSourceType};
use mln_style::source::SourceData;
use mln_style::tileset::VectorEncoding;
use mln_style::types::FillExtrusionRoofShapeType;

/// Complete static capability profile extracted from a parsed [`Style`].
#[derive(Clone, Debug)]
pub struct StyleProfile {
    pub name: String,
    pub layer_count: usize,
    pub source_count: usize,
    pub layer_types: BTreeSet<String>,
    pub source_types: BTreeSet<String>,
    pub fill_extrusion_roofs: bool,
    pub needs_text: bool,
    pub needs_mvt: bool,
    pub needs_mlt: bool,
    pub needs_vector_layout: bool,
    pub needs_pmtiles: bool,
    pub needs_video: bool,
    pub needs_terrain: bool,
    pub needs_globe: bool,
    pub needs_sky: bool,
    pub needs_fog: bool,
    pub needs_shadows: bool,
    pub needs_3d_light: bool,
    pub needs_spatial_exprs: bool,
    pub needs_locale_exprs: bool,
    pub needs_font_faces: bool,
    pub needs_sprites: bool,
    pub builtin_functions: BTreeSet<String>,
    pub special_forms: BTreeSet<String>,
    pub expr_count: usize,
    pub zoom_stops: Vec<f32>,
}

const SPECIAL_FORMS: &[&str] = &[
    "==",
    "!=",
    "<",
    "<=",
    ">",
    ">=",
    "all",
    "any",
    "array",
    "boolean",
    "number",
    "object",
    "string",
    "at",
    "in",
    "case",
    "coalesce",
    "collator",
    "distance",
    "format",
    "image",
    "interpolate",
    "interpolate-hcl",
    "interpolate-lab",
    "interpolate-oklch",
    "interpolate-oklab",
    "length",
    "let",
    "literal",
    "match",
    "number-format",
    "step",
    "to-boolean",
    "to-color",
    "to-padding",
    "to-number",
    "to-string",
    "var",
    "within",
    "index-of",
    "slice",
    "semiliteral",
    "format-section-override",
];

fn walk_serialized_expr(v: &FeatureValue, specials: &mut BTreeSet<String>, funcs: &mut BTreeSet<String>) {
    let FeatureValue::Array(items) = v else {
        return;
    };
    let Some(FeatureValue::String(op)) = items.first() else {
        return;
    };
    if SPECIAL_FORMS.contains(&op.as_str()) {
        specials.insert(op.clone());
    } else if op != "linear" && op != "exponential" && op != "cubic-bezier" {
        funcs.insert(op.clone());
    }
    // Skip literal payloads and match branch labels (which can be string arrays).
    if op == "literal" {
        return;
    }
    if op == "match" && items.len() >= 4 {
        walk_serialized_expr(&items[1], specials, funcs);
        let mut i = 2;
        while i + 1 < items.len() {
            // items[i] is label(s), items[i + 1] is output expression.
            walk_serialized_expr(&items[i + 1], specials, funcs);
            i += 2;
        }
        if i < items.len() {
            walk_serialized_expr(&items[i], specials, funcs);
        }
        return;
    }
    if op.starts_with("interpolate") && items.len() >= 5 {
        // items[1] is interpolation type, items[2] is input, then (stop, out) pairs.
        walk_serialized_expr(&items[2], specials, funcs);
        let mut i = 3;
        while i + 1 < items.len() {
            walk_serialized_expr(&items[i + 1], specials, funcs);
            i += 2;
        }
        return;
    }
    if op == "step" && items.len() >= 4 {
        walk_serialized_expr(&items[1], specials, funcs);
        walk_serialized_expr(&items[2], specials, funcs);
        let mut i = 3;
        while i + 1 < items.len() {
            walk_serialized_expr(&items[i + 1], specials, funcs);
            i += 2;
        }
        return;
    }
    for child in &items[1..] {
        walk_serialized_expr(child, specials, funcs);
    }
}

fn url_is_pmtiles(url: &str) -> bool {
    url.starts_with("pmtiles://")
}

/// Analyzes a parsed [`Style`] into a [`StyleProfile`].
#[must_use]
pub fn analyze_style(style: &Style) -> StyleProfile {
    let mut layer_types = BTreeSet::new();
    let mut source_types = BTreeSet::new();
    let mut fill_extrusion_roofs = false;
    let mut needs_text = false;
    let mut needs_mvt = false;
    let mut needs_mlt = false;
    let mut needs_vector_layout = false;
    let mut needs_pmtiles = url_is_pmtiles(style.glyph_url())
        || style.sprites().iter().any(|s| url_is_pmtiles(&s.sprite_url));

    for source in style.sources().iter() {
        let kind = source.info().name().to_owned();
        source_types.insert(kind.clone());
        match kind.as_str() {
            "vector" => {
                needs_vector_layout = true;
                if let Some(data) = SourceData::<VectorSourceType>::recover(source) {
                    if data.options.url.as_deref().is_some_and(url_is_pmtiles)
                        || data.options.tileset.tiles.iter().flatten().any(|u| url_is_pmtiles(u))
                    {
                        needs_pmtiles = true;
                    }
                    match data.options.tileset.vector_encoding {
                        Some(VectorEncoding::Mlt) => needs_mlt = true,
                        Some(VectorEncoding::Mapbox) | None => needs_mvt = true,
                    }
                } else {
                    needs_mvt = true;
                }
            }
            "raster" => {
                if let Some(data) = SourceData::<RasterSourceType>::recover(source)
                    && (data.options.url.as_deref().is_some_and(url_is_pmtiles)
                        || data.options.tileset.tiles.iter().flatten().any(|u| url_is_pmtiles(u)))
                {
                    needs_pmtiles = true;
                }
            }
            "raster-dem" => {
                if let Some(data) = SourceData::<RasterDemSourceType>::recover(source)
                    && (data.options.url.as_deref().is_some_and(url_is_pmtiles)
                        || data.options.tileset.tiles.iter().flatten().any(|u| url_is_pmtiles(u)))
                {
                    needs_pmtiles = true;
                }
            }
            "geojson" => {
                needs_vector_layout = true;
                let _ = SourceData::<GeoJsonSourceType>::recover(source);
            }
            _ => {}
        }
    }

    for layer in style.layers() {
        let kind = layer.style().type_name().to_owned();
        layer_types.insert(kind.clone());
        if kind == "fill-extrusion"
            && let Some(fe) = LayerStyle::<FillExtrusion>::recover_ref(layer.style().as_ref())
            && !matches!(
                fe.layout.fill_extrusion_roof_shape,
                PropertyValue::Undefined | PropertyValue::Constant(FillExtrusionRoofShapeType::Flat)
            )
        {
            fill_extrusion_roofs = true;
        }
        if kind == "symbol"
            && let Some(sym) = LayerStyle::<Symbol>::recover_ref(layer.style().as_ref())
            && !matches!(sym.layout.text_field, PropertyValue::Undefined)
        {
            needs_text = true;
        }
    }

    let needs_video = source_types.contains("video");
    let needs_terrain = style.terrain().is_some();
    let needs_globe = match style.projection().kind() {
        PropertyValue::Undefined => false,
        PropertyValue::Constant(def) => !matches!(def.from.as_str(), "mercator" | "identity") || !matches!(def.to.as_str(), "mercator" | "identity"),
        PropertyValue::Expression(_) => true,
    };
    let needs_sky = style.sky().is_some();
    let needs_fog = needs_sky;

    let light_props = &style.light().properties;
    let light_has_intensity = !matches!(light_props.intensity.value, PropertyValue::Undefined);
    let light_has_shadow = !matches!(light_props.shadow_intensity.value, PropertyValue::Undefined);
    let light_has_ground = !matches!(light_props.ground_lighting_mix.value, PropertyValue::Undefined);
    let needs_3d_light = light_has_intensity || light_has_ground;
    let needs_shadows = light_has_shadow;

    // Collect every Expr in the style using the exact wire serializer hook.
    let collected = collect_expressions_during(|| {
        let _ = style.to_wire();
    });
    let mut builtin_functions = BTreeSet::new();
    let mut special_forms = BTreeSet::new();
    let mut zooms = BTreeSet::<i32>::new();
    for z in [0, 2, 5, 8, 12, 16, 20] {
        zooms.insert(z * 10);
    }

    // Deduplicate expressions by pointer so counts reflect unique style expressions.
    let mut seen_ptrs = std::collections::HashSet::new();
    let mut unique_exprs: Vec<Expr> = Vec::new();
    for (ptr, expr) in collected {
        if seen_ptrs.insert(ptr) {
            unique_exprs.push(expr);
        }
    }

    for expr in &unique_exprs {
        let serialized = expr.serialize();
        walk_serialized_expr(&serialized, &mut special_forms, &mut builtin_functions);
        if expr.has(Dependency::ZOOM) {
            let stops = match extract_zoom_curve(expr) {
                ZoomCurveInfo::None => Vec::new(),
                ZoomCurveInfo::Step(s)
                | ZoomCurveInfo::Exponential { stops: s, .. }
                | ZoomCurveInfo::CubicBezier { stops: s, .. } => s,
            };
            for s in stops {
                zooms.insert((s * 10.0).round() as i32);
            }
        }
    }

    let needs_spatial_exprs = special_forms.contains("within") || special_forms.contains("distance");
    let needs_locale_exprs = special_forms.contains("collator")
        || special_forms.contains("number-format")
        || builtin_functions.contains("resolved-locale");

    let zoom_stops = zooms.into_iter().map(|z| z as f32 / 10.0).collect();

    StyleProfile {
        name: style.name().to_owned(),
        layer_count: style.layers().len(),
        source_count: style.sources().len(),
        layer_types,
        source_types,
        fill_extrusion_roofs,
        needs_text,
        needs_mvt,
        needs_mlt,
        needs_vector_layout,
        needs_pmtiles,
        needs_video,
        needs_terrain,
        needs_globe,
        needs_sky,
        needs_fog,
        needs_shadows,
        needs_3d_light,
        needs_spatial_exprs,
        needs_locale_exprs,
        needs_font_faces: style.font_faces().is_some_and(|f| !f.is_empty()),
        needs_sprites: !style.sprites().is_empty(),
        builtin_functions,
        special_forms,
        expr_count: unique_exprs.len(),
        zoom_stops,
    }
}
