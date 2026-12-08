// The layout keeps owned `SymbolFeature`s (see feature.rs), not the tile's
// layer, so it can wait for glyphs and images across worker messages.

mod bucket_writer;
mod glyph_table;
mod instances;
mod shaping;

use std::borrow::Cow;
use std::sync::Arc;

use glam::Vec2;
use mln_engine::MapMode;
use mln_engine::image::ImageType;
use mln_engine::layer::{BuildCx, EvaluatedLayer, Layout, LayoutCx, layers_by_id};
use mln_engine::placement::Overlap;
use mln_engine::text::glyph::{GlyphFont, GlyphID};
use mln_engine::text::shaping::upright_characters;
use mln_engine::text::tagged_string::SectionOptions;
use mln_engine::text::{TaggedString, TextOrientation, shape_arabic};
use mln_engine::tile::cut::{AncestorFeature, Uncut};
use mln_style::collections::VecMap;
use mln_style::constants::{EXTENT, TILE_SIZE_D};
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::expression::{EvaluationContext, GlobalStateMap};
use mln_style::feature::{GeometryCollection, GeometryTileFeature as _};
use mln_style::geometry::FeatureType;
use mln_style::hash::HashSet;
use mln_style::layer::LayerStyle;
use mln_style::layers::Symbol;
use mln_style::layers::symbol_layer_properties::SymbolLayoutProperties;
use mln_style::property::evaluated::Evaluated;
use mln_style::property::stage::{PossiblyEvaluated, Unevaluated};
use mln_style::property::value::PropertyValue;
use mln_style::tile_id::CanonicalTileID;
use mln_style::types::{
    AlignmentType, SymbolPlacementType, SymbolZOrderType, TextRotationAlignmentType, TextTransformType,
    TextWritingModeType, VariableAnchorOffsetCollection,
};
use mln_style::{PropertyEvaluationParameters, StyleValue as _, i18n};

use self::glyph_table::GlyphTypeTables;
use crate::layers::sort_by_sort_key;
use crate::layers::symbol::anchor::Anchor;
use crate::layers::symbol::bucket::{CameraFilter, SortKeyRange, SymbolBucket};
use crate::layers::symbol::feature::{SymbolFeature, VerticalText};
use crate::layers::symbol::instance::{LaidOutSymbol, SymbolInstancePools};
use crate::layers::symbol::merge_lines::merge_joined_lines;
use crate::layers::symbol::placement::collision::{icon_overlap, text_overlap};

/// How a cut tile's ancestor's units map to the tile's.
#[derive(Clone, Copy, Debug)]
struct CutTransform {
    /// The tile's units in one of the ancestor's.
    scale: f64,
    /// Where the ancestor's origin is in the tile's units.
    origin: [f64; 2],
}

impl CutTransform {
    /// `point`, in the ancestor's units, in the tile's.
    fn to_cut(self, point: Vec2) -> Vec2 {
        let [x, y] = [0, 1].map(|axis| f64::from(point[axis]) * self.scale + self.origin[axis]);
        Vec2::new(x as f32, y as f32)
    }
}

/// The ancestor's features within a tile of the cut tile, not in it, whose
/// first lines connect, end to end, to a first line of one in it: those
/// whose lines may merge with its features'. In the ancestor's order.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn joinable(uncut: Uncut<'_>, len: usize) -> Vec<&AncestorFeature> {
    fn ends(geometry: &GeometryCollection) -> Option<[(i16, i16); 2]> {
        let line = geometry.first()?;
        let (first, last) = (line.first()?, line.last()?);
        Some([(first.x, first.y), (last.x, last.y)])
    }
    let mut connected: HashSet<(i16, i16)> = HashSet::default();
    for i in 0..len {
        if let Some(geom) = uncut.geometry(i)
            && let Some(e) = ends(geom)
        {
            connected.insert(e[0]);
            connected.insert(e[1]);
        }
    }
    let nearby: Vec<&AncestorFeature> = uncut.nearby(i64::from(EXTENT)).collect();
    let mut pending: Vec<(usize, [(i16, i16); 2])> = Vec::new();
    for (i, &feature) in nearby.iter().enumerate() {
        if let Ok(geom) = feature.geometries()
            && let Some(e) = ends(geom.as_ref())
        {
            pending.push((i, e));
        }
    }
    let mut joining = vec![false; nearby.len()];
    loop {
        let mut found = false;
        let mut idx = 0;
        while idx < pending.len() {
            let (i, ends) = pending[idx];
            if !connected.contains(&ends[0]) && !connected.contains(&ends[1]) {
                idx += 1;
                continue;
            }
            connected.insert(ends[0]);
            connected.insert(ends[1]);
            joining[i] = true;
            found = true;
            pending.swap_remove(idx);
        }
        if !found {
            break;
        }
    }
    let mut out = Vec::new();
    for (i, feature) in nearby.into_iter().enumerate() {
        if joining[i] {
            out.push(feature);
        }
    }
    out
}

/// Whether `text-field` is set: a constant that is not empty, or an
/// expression.
fn has_text_field(layout: &SymbolLayoutProperties<PossiblyEvaluated>) -> bool {
    layout.text_field.constant().is_none_or(|t| !t.is_empty())
}
fn has_text_font(layout: &SymbolLayoutProperties<PossiblyEvaluated>) -> bool {
    layout.text_font.constant().is_none_or(|t| !t.is_empty())
}
fn has_icon_image(layout: &SymbolLayoutProperties<PossiblyEvaluated>) -> bool {
    layout.icon_image.constant().is_none_or(|t| !t.is_empty())
}

pub(crate) fn create_layout(
    unevaluated: &SymbolLayoutProperties<Unevaluated>,
    zoom: f64,
    canonical: CanonicalTileID,
    global_state: Option<Arc<GlobalStateMap>>,
) -> SymbolLayoutProperties<PossiblyEvaluated> {
    let mut evaluation_parameters = PropertyEvaluationParameters::new(zoom);
    evaluation_parameters.global_state = global_state;
    evaluation_parameters.canonical = Some(canonical);
    let mut layout = unevaluated.evaluate(&evaluation_parameters);

    // Each icon resolves its own `icon-rotation-alignment`, and the
    // `icon-pitch-alignment` that follows it (`icon_rotates_with_map`).
    let placement = layout.symbol_placement.clone();
    if *layout.text_rotation_alignment.uniform() == TextRotationAlignmentType::Auto {
        layout.text_rotation_alignment = Evaluated::Constant(if *placement.uniform() == SymbolPlacementType::Point {
            TextRotationAlignmentType::Viewport
        } else {
            TextRotationAlignmentType::Map
        });
    }

    // If unspecified `text-pitch-alignment` inherits `text-rotation-alignment`,
    // and `viewport-glyph` pitches with the viewport.
    if *layout.text_pitch_alignment.uniform() == AlignmentType::Auto {
        layout.text_pitch_alignment =
            Evaluated::Constant(if *layout.text_rotation_alignment.uniform() == TextRotationAlignmentType::Map {
                AlignmentType::Map
            } else {
                AlignmentType::Viewport
            });
    }

    layout
}

/// The context to evaluate `feature`'s layout at `zoom` in, in the tile
/// `canonical` of the world square of `world`.
fn feature_context<'a>(
    zoom: f64,
    feature: &'a SymbolFeature,
    canonical: &'a CanonicalTileID,
    world: &'a WorldMapping,
) -> EvaluationContext<'a> {
    EvaluationContext::with_zoom_feature(zoom, Some(feature))
        .with_canonical_tile_id(Some(canonical))
        .with_world(Some(world))
}

fn evaluate_size(value: &PropertyValue<f32>, context: &EvaluationContext<'_>, default: f32) -> f32 {
    match value {
        PropertyValue::Undefined => default,
        PropertyValue::Constant(v) => *v,
        PropertyValue::Expression(expr) => expr.evaluate(context, default),
    }
}

#[expect(clippy::too_many_arguments, reason = "shared text run flush helper for SymbolLayout::lay_out")]
fn flush_sub_string(
    sub_string: &mut Vec<char>,
    sub_string_type: GlyphFont,
    key_section: bool,
    section_scale: f32,
    section_font_stack: &[String],
    text_color: Option<mln_style::color::Color>,
    vertical_align: mln_style::types::VerticalAlign,
    formatted_text: &mut TaggedString,
    glyphs: &mut mln_engine::text::glyph::GlyphDependencies,
) {
    if sub_string.is_empty() {
        return;
    }
    if sub_string_type == GlyphFont::FontPBF
        && let Cow::Owned(shaped) = shape_arabic(sub_string)
    {
        *sub_string = shaped;
    }
    let mut options = SectionOptions::new(section_scale, section_font_stack.to_vec(), sub_string_type, text_color);
    options.key_section = key_section;
    options.vertical_align = vertical_align;
    formatted_text.add_text_section(sub_string, options);
    if sub_string_type != GlyphFont::FontPBF {
        glyphs
            .shapes
            .entry(section_font_stack.to_vec())
            .or_default()
            .entry((sub_string_type, TextOrientation::Horizontal))
            .or_default()
            .insert(sub_string.clone());
    }
    sub_string.clear();
}

pub(crate) struct SymbolLayout {
    pub(crate) layer_paint_properties: VecMap<String, Arc<EvaluatedLayer<Symbol>>>,
    /// Shared by every symbol's `IndexedSubfeature`, which placement clones
    /// for each symbol it places.
    pub(crate) bucket_leader_id: Arc<str>,
    symbols: Vec<LaidOutSymbol>,
    symbol_instance_pools: SymbolInstancePools,
    pub(crate) sort_key_ranges: Vec<SortKeyRange>,

    compare_text: VecMap<String, Vec<Anchor>>,

    /// The source layer's name, shared like `bucket_leader_id`.
    source_layer_name: Arc<str>,
    /// The leader's filter, where it reads the camera: placement evaluates
    /// what layout doesn't of it.
    camera_filter: Option<Box<CameraFilter>>,
    overscaling: f32,
    zoom: f64,
    canonical_id: CanonicalTileID,
    /// The mapping of the map's world square, which the tile divides.
    world: WorldMapping,
    mode: MapMode,
    pixel_ratio: f32,
    tile_pixel_ratio: f32,

    icons_need_linear: bool,
    sort_features_by_y: bool,
    sort_features_by_key: bool,
    allow_vertical_placement: bool,
    icons_in_text: bool,
    placement_modes: Vec<TextWritingModeType>,

    text_size: PropertyValue<f32>,
    icon_size: PropertyValue<f32>,
    text_radial_offset: PropertyValue<f32>,
    text_variable_anchor_offset: PropertyValue<VariableAnchorOffsetCollection>,

    layout: Arc<SymbolLayoutProperties<PossiblyEvaluated>>,
    leader_style: Arc<LayerStyle<Symbol>>,
    global_state: Option<Arc<GlobalStateMap>>,

    features: Vec<SymbolFeature>,

    /// For a tile cut from an ancestor, how the ancestor's units map to the
    /// tile's: the features it lays labels out along whole are in the
    /// ancestor's.
    cut: Option<CutTransform>,

    /// Whether a feature has text that font files shape, which
    /// `finalize_symbols` takes the shaping of.
    has_font_text: bool,
}

impl SymbolLayout {
    /// Selects the features of `cx`'s group, evaluates their text and
    /// icons, and asks for their glyphs and images.
    fn lay_out(cx: &mut LayoutCx<'_, Symbol>) -> Result<Self, Error> {
        fn capture<T>(property_value: &mut PropertyValue<T>, global_state: Option<&Arc<GlobalStateMap>>) {
            if let Some(expression) = property_value.as_expression_mut() {
                expression.capture_global_state(global_state.cloned());
            }
        }

        let layers = cx.layers();
        let tile_id = cx.tile();
        let global_state = cx.global_state();
        let leader = &*layers[0].style;
        let overscaling = tile_id.overscale_factor() as f32;
        let zoom = f64::from(tile_id.overscaled_z);
        let tile_size = (TILE_SIZE_D * f64::from(overscaling)) as u32;
        let tile_pixel_ratio = EXTENT as f32 / tile_size as f32;
        let layout = Arc::new(create_layout(&leader.layout, zoom, tile_id.canonical, global_state.cloned()));

        let mut this = SymbolLayout {
            layer_paint_properties: VecMap::new(),
            bucket_leader_id: Arc::from(leader.id.as_str()),
            symbols: Vec::new(),
            symbol_instance_pools: SymbolInstancePools::default(),
            sort_key_ranges: Vec::new(),
            compare_text: VecMap::new(),
            source_layer_name: Arc::from(cx.source_layer_name()),
            camera_filter: None,
            overscaling,
            zoom,
            canonical_id: tile_id.canonical,
            world: cx.world().clone(),
            mode: cx.mode(),
            pixel_ratio: cx.pixel_ratio(),
            tile_pixel_ratio,
            icons_need_linear: false,
            sort_features_by_y: false,
            sort_features_by_key: false,
            allow_vertical_placement: false,
            icons_in_text: false,
            placement_modes: Vec::new(),
            text_size: leader.layout.text_size.clone(),
            icon_size: leader.layout.icon_size.clone(),
            text_radial_offset: leader.layout.text_radial_offset.clone(),
            text_variable_anchor_offset: leader.layout.text_variable_anchor_offset.clone(),
            layout,
            leader_style: Arc::clone(&layers[0].style),
            global_state: global_state.cloned(),
            features: Vec::new(),
            cut: None,
            has_font_text: false,
        };

        // These property values are retained unevaluated; capture the
        // global state so that later evaluations can resolve "global-state"
        // expressions.
        capture(&mut this.text_size, global_state);
        capture(&mut this.icon_size, global_state);
        capture(&mut this.text_radial_offset, global_state);
        capture(&mut this.text_variable_anchor_offset, global_state);

        if leader.filter.reads_camera() {
            this.camera_filter = Some(Box::new(CameraFilter {
                filter: leader.filter.clone(),
                source_layer: Arc::clone(&this.source_layer_name),
                global_state: global_state.cloned(),
            }));
        }

        let layout = Arc::clone(&this.layout);
        let has_text = has_text_field(&layout) && has_text_font(&layout);
        let has_icon = has_icon_image(&layout);

        if !has_text && !has_icon {
            return Ok(this);
        }

        let has_symbol_sort_key = !leader.layout.symbol_sort_key.is_undefined();
        let symbol_z_order = &layout.symbol_z_order;
        this.sort_features_by_key = *symbol_z_order.uniform() != SymbolZOrderType::ViewportY && has_symbol_sort_key;
        let z_order_by_viewport_y = *symbol_z_order.uniform() == SymbolZOrderType::ViewportY
            || (*symbol_z_order.uniform() == SymbolZOrderType::Auto && !this.sort_features_by_key);
        this.sort_features_by_y = z_order_by_viewport_y
            && (text_overlap(&layout) != Overlap::Never
                || icon_overlap(&layout) != Overlap::Never
                || *layout.text_ignore_placement.uniform()
                || *layout.icon_ignore_placement.uniform());
        if *layout.symbol_placement.uniform() == SymbolPlacementType::Point {
            // Remove duplicates and preserve order.
            let mut placement_modes = Vec::new();
            for &placement_mode in layout.text_writing_mode.uniform() {
                this.allow_vertical_placement |= placement_mode == TextWritingModeType::Vertical;
                if !placement_modes.contains(&placement_mode) {
                    placement_modes.push(placement_mode);
                }
            }
            this.placement_modes = placement_modes;
        }

        this.layer_paint_properties = layers_by_id(layers);

        // Determine glyph dependencies
        let geometry_layer = cx.source_layer()?;
        let canonical_id = this.canonical_id;
        let world = cx.world();
        let font_faces = cx.font_faces();
        let available_images = cx.available_images();
        let unavailable_images = cx.unavailable_images();
        let context = cx.filter_context().with_font_faces(font_faces.map(|faces| &**faces));
        let selection = cx.select(&geometry_layer, context);
        let mut glyph_type_tables = GlyphTypeTables::new(font_faces.cloned(), cx.has_glyphs());
        let placement = *layout.symbol_placement.uniform();
        let uncut = geometry_layer.uncut();
        this.cut = uncut.map(|uncut| CutTransform { scale: uncut.scale(), origin: uncut.to_cut([0.0, 0.0]) });
        // A feature that only joins the lines of those in the tile: its own
        // lines don't reach it, so it takes none of its symbols.
        let mut joining = Vec::new();
        let may_be_vertical = this.allow_vertical_placement
            || (*layout.text_rotation_alignment.uniform() != TextRotationAlignmentType::Viewport
                && placement != SymbolPlacementType::Point);
        let mut process_feature = |mut ft: SymbolFeature, joins: bool| {
            let ctx = feature_context(zoom, &ft, &canonical_id, world);
            if has_text {
                let formatted = layout.text_field.evaluate(
                    &ctx.with_available_images(Some(available_images))
                        .with_unavailable_images(Some(unavailable_images))
                        .with_font_faces(font_faces.map(|faces| &**faces)),
                );
                let text_transform = layout.text_transform.evaluate(&ctx);
                let base_font_stack: Cow<'_, [String]> = if layout.text_font.is_constant() {
                    Cow::Borrowed(layout.text_font.uniform())
                } else {
                    Cow::Owned(layout.text_font.evaluate(&ctx))
                };

                let mut formatted_text = TaggedString::default();
                // Vertical layout reads the runs of a label that stands
                // upright in places, such as digits among CJK, a character
                // at a time: where the layer can lay text out vertically,
                // the device's fonts shape only such a label's complex
                // scripts.
                let mut upright = false;
                if may_be_vertical {
                    'upright: for section in &formatted.sections {
                        for c in section.text.chars() {
                            if i18n::has_upright_vertical_orientation(c) {
                                upright = true;
                                break 'upright;
                            }
                        }
                    }
                }

                for section in &formatted.sections {
                    if let Some(image) = &section.image {
                        // An empty image name means no image, so it is not an image
                        // dependency.
                        if !image.is_empty() {
                            cx.need_image(image.id(), ImageType::Icon);
                        }
                        formatted_text.add_image_section(image.id(), section.vertical_align.unwrap_or_default());
                        continue;
                    }
                    let text = match text_transform {
                        TextTransformType::Uppercase => Cow::Owned(mln_style::string::to_uppercase(&section.text)),
                        TextTransformType::Lowercase => Cow::Owned(mln_style::string::to_lowercase(&section.text)),
                        TextTransformType::None => Cow::Borrowed(section.text.as_str()),
                    };

                    // Only the sections that draw from glyph PBFs take their
                    // Arabic presentation forms. A font file needs the
                    // letters themselves, to apply its own joining rules.
                    let section_scale = section.font_scale.unwrap_or(1.0) as f32;
                    let section_font_stack = section.font_stack.as_deref().unwrap_or(&base_font_stack);
                    let glyph_types = glyph_type_tables.get(section_font_stack);
                    let type_of = |c: char, previous: GlyphFont| match glyph_types.get(c, previous) {
                        GlyphFont::SYSTEM if upright && i18n::char_in_supported_script(c) => GlyphFont::FontPBF,
                        font => font,
                    };

                    let mut sub_string: Vec<char> = Vec::new();
                    // An empty string's first character is the terminating NUL.
                    let mut sub_string_type = type_of(text.chars().next().unwrap_or('\0'), GlyphFont::FontPBF);

                    for ch in text.chars() {
                        let ch_type = type_of(ch, sub_string_type);
                        if ch_type != sub_string_type {
                            flush_sub_string(
                                &mut sub_string,
                                sub_string_type,
                                false,
                                section_scale,
                                section_font_stack,
                                section.text_color,
                                section.vertical_align.unwrap_or_default(),
                                &mut formatted_text,
                                cx.glyphs(),
                            );
                            sub_string_type = ch_type;
                        }
                        sub_string.push(ch);
                    }
                    flush_sub_string(
                        &mut sub_string,
                        sub_string_type,
                        true,
                        section_scale,
                        section_font_stack,
                        section.text_color,
                        section.vertical_align.unwrap_or_default(),
                        &mut formatted_text,
                        cx.glyphs(),
                    );
                }

                // A label that font faces shape and that may be laid out
                // vertically also shapes its font sections' runs for that
                // layout: the runs that stand upright top to bottom.
                if may_be_vertical
                    && formatted_text.has_font_sections()
                    && formatted_text.allows_vertical_writing_mode()
                {
                    let upright = upright_characters(formatted_text.text(), this.allow_vertical_placement, |i| {
                        formatted_text.sections()[usize::from(formatted_text.section_index(i))].image_id.is_none()
                    });
                    for (range, section_index, orientation) in shaping::vertical_runs(&formatted_text, &upright) {
                        let section = &formatted_text.sections()[usize::from(section_index)];
                        if section.font != GlyphFont::FontPBF && section.image_id.is_none() {
                            cx.glyphs()
                                .shapes
                                .entry(section.font_stack.clone())
                                .or_default()
                                .entry((section.font, orientation))
                                .or_default()
                                .insert(formatted_text.text()[range].to_vec());
                        }
                    }
                    ft.vertical_text = Some(Box::new(VerticalText::Upright(upright)));
                }

                let verticalize = may_be_vertical && formatted_text.allows_vertical_writing_mode();

                // Collect the glyphs of each run of characters in one
                // section, looking up the run's font stack once.
                let styled = formatted_text.styled_text();
                let mut start = 0;
                for run in styled.styles.chunk_by(|a, b| a == b) {
                    let chars = &styled.text[start..start + run.len()];
                    start += run.len();
                    let section = &formatted_text.sections()[usize::from(run[0])];
                    if section.image_id.is_some() {
                        continue;
                    }
                    let dependencies = cx.glyphs().glyphs.get_or_insert_with(&section.font_stack, Default::default);
                    if section.font == GlyphFont::FontPBF {
                        // Glyph PBFs have no glyphs beyond the BMP.
                        for &c in chars {
                            if let Some(id) = GlyphID::from_char(c) {
                                dependencies.insert(id);
                            }
                            if verticalize
                                && let Some(id) = i18n::verticalize_punctuation(c).and_then(GlyphID::from_char)
                            {
                                dependencies.insert(id);
                            }
                        }
                    } else {
                        // A face's glyph 0 stands for its font file; the
                        // device's fonts have none to load.
                        if section.font != GlyphFont::SYSTEM {
                            dependencies.insert(GlyphID::with_type(0, section.font));
                        }
                        this.has_font_text = true;
                    }
                }
                ft.formatted_text = Some(formatted_text);
            }

            if joins {
                if ft.formatted_text.is_some() {
                    joining.push(ft);
                }
                return;
            }

            if has_icon || this.sort_features_by_key {
                let ctx = feature_context(zoom, &ft, &canonical_id, world);
                let found_icon = if has_icon {
                    let icon = layout.icon_image.evaluate(
                        &ctx.with_available_images(Some(available_images))
                            .with_unavailable_images(Some(unavailable_images)),
                    );
                    if icon.is_empty() {
                        None
                    } else {
                        cx.need_image(icon.id(), ImageType::Icon);
                        Some(icon)
                    }
                } else {
                    None
                };
                let sort_key = if (ft.formatted_text.is_some() || found_icon.is_some()) && this.sort_features_by_key {
                    Some(layout.symbol_sort_key.evaluate(&ctx))
                } else {
                    None
                };
                if let Some(icon) = found_icon {
                    ft.icon = Some(icon);
                }
                if let Some(key) = sort_key {
                    ft.sort_key = key;
                }
            }

            if ft.formatted_text.is_some() || ft.icon.is_some() {
                this.features.push(ft);
            }
        };

        for i in selection.candidates(geometry_layer.len()) {
            let feature = geometry_layer.feature(i)?;
            if !selection.selects(&feature) {
                continue;
            }
            let geometry = feature.geometry()?.into_owned();
            let mut ft = SymbolFeature::new(&feature, geometry);
            ft.index = i;
            // A cut tile lays labels out along its lines, and in its
            // polygons, whole: in the ancestor's units.
            if let Some(whole) = uncut.and_then(|uncut| uncut.geometry(i))
                && (placement != SymbolPlacementType::Point || ft.feature_type() == FeatureType::Polygon)
            {
                ft.set_geometry(whole.clone());
            }
            process_feature(ft, false);
        }
        if let Some(uncut) = uncut.filter(|_| placement == SymbolPlacementType::Line) {
            for feature in joinable(uncut, geometry_layer.len()) {
                if !selection.evaluates(feature) {
                    continue;
                }
                let mut ft = SymbolFeature::new(feature, GeometryCollection::default());
                ft.set_geometry(feature.geometries().map_or_else(|_| GeometryCollection::default(), Cow::into_owned));
                process_feature(ft, true);
            }
        }
        drop(geometry_layer);

        if this.sort_features_by_key {
            sort_by_sort_key(&mut this.features, |f| f.sort_key);
        }

        if placement == SymbolPlacementType::Line {
            merge_joined_lines(&mut this.features, joining);
        }

        Ok(this)
    }
}

impl Layout<Symbol> for SymbolLayout {
    type Bucket = SymbolBucket;

    /// A symbol layout always waits for its glyphs and images.
    fn needs_resources(_group: &[Arc<EvaluatedLayer<Symbol>>]) -> bool {
        true
    }

    fn new(cx: &mut LayoutCx<'_, Symbol>) -> Result<Self, Error> {
        SymbolLayout::lay_out(cx)
    }

    /// With `resolved`, applies the shaping of the text that font faces
    /// draw and prepares the symbols, and has no bucket without symbols.
    fn build(mut self, cx: &mut BuildCx<'_, Symbol>) -> Result<Option<SymbolBucket>, Error> {
        if let Some(resolved) = cx.resolved() {
            if self.has_font_text {
                self.finalize_symbols(resolved.shaping());
            }
            self.prepare_symbols(resolved.glyphs(), resolved.icons());
            if self.symbols.is_empty() {
                return Ok(None);
            }
        }
        let bucket = self.build_bucket(cx.first_load(), cx.canonical(), cx.world());
        Ok(bucket.has_data().then_some(bucket))
    }
}

#[cfg(test)]
mod tests {
    use geo_types::{Geometry, LineString};
    use mln_engine::tile::TileData;
    use mln_engine::tile::cut::{Ancestor, Cut, CutData};
    use mln_style::feature::{Feature, GeometryTileFeature, Identifier, PropertyMap};

    use super::*;

    #[test]
    fn a_cut_tile_joins_the_lines_that_connect_to_its_own() {
        let half = (EXTENT / 2) as i16;
        let line = |id: u64, points: Vec<(i16, i16)>| Feature {
            geometry: Some(Geometry::LineString(LineString::from(points))),
            properties: Arc::new(PropertyMap::new()),
            id: Identifier::Uint(id),
        };
        // The cut tile is the ancestor's north-west quarter: 0 and 2 reach
        // it, 1 continues 2 away from it, and 3 is near but apart.
        let lines = vec![
            line(0, vec![(half - 400, 100), (half - 100, 100)]),
            line(1, vec![(half + 600, 100), (half + 900, 100)]),
            line(2, vec![(half - 100, 100), (half + 600, 100)]),
            line(3, vec![(half + 600, 300), (half + 900, 300)]),
        ];
        let ancestor = Arc::new(Ancestor::new(TileData::Features(Arc::new(lines))));
        let cut = Cut::of(&CanonicalTileID::new(1, 0, 0), 0).expect("a cut");
        let data = TileData::Cut(Arc::new(CutData::new(ancestor, cut)));
        let layer = data.layer("lines").unwrap().unwrap();
        let joining: Vec<_> =
            joinable(layer.uncut().unwrap(), layer.len()).into_iter().map(GeometryTileFeature::id).collect();
        assert_eq!(joining, [Identifier::Uint(1)]);
    }
}
