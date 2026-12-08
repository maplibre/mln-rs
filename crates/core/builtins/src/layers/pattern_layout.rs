// A pattern layout lays out the features of a layer type whose spec
// (`PatternLayoutSpec`) says how it reads patterns and sort keys; the fill
// and line specs are below. A layout that sorts its features by key, which
// the spec's `sorted` asks for, sorts them once it has accepted them all.
//
// A `TileLayer` borrows its tile data, so the layout keeps the
// feature *indices* it accepted (`PatternFeature::i`) and gets the features
// again when it builds the bucket.

use std::sync::Arc;

use mln_engine::image::ImageType;
use mln_engine::layer::binders::{PatternDependency, PatternLayerMap};
use mln_engine::layer::{Bucket, BuildCx, EvaluatedLayer, Layout, LayoutCx};
use mln_engine::text::atlas::ImagePositions;
use mln_engine::tile::TileLayer;
use mln_style::collections::VecSet;
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::expression::{EvaluationContext, Image, UnavailableImages};
use mln_style::feature::{GeometryCollection, GeometryTileFeature};
use mln_style::geometry::FeatureType;
use mln_style::layer::StyleLayerType;
use mln_style::layers::fill_layer::rounds_corners;
use mln_style::layers::fill_layer_properties::FillLayoutProperties;
use mln_style::layers::line_layer_properties::LineLayoutProperties;
use mln_style::layers::{Fill, Line};
use mln_style::property::evaluated::Evaluated;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::tile_id::CanonicalTileID;
use mln_style::{PropertyEvaluationParameters, StyleValue as _};
#[cfg(not(target_family = "wasm"))]
use smallvec::SmallVec;

#[cfg(not(target_family = "wasm"))]
type PatternProps<'a> = SmallVec<[(&'a str, &'a Evaluated<Image>); 4]>;
#[cfg(target_family = "wasm")]
type PatternProps<'a> = Vec<(&'a str, &'a Evaluated<Image>)>;

fn collect_patterns<S: PatternLayoutSpec>(group: &[Arc<EvaluatedLayer<S::Type>>]) -> PatternProps<'_> {
    let mut patterns = PatternProps::with_capacity(group.len());
    for layer in group {
        patterns.push((layer.style.id.as_str(), S::pattern_property(layer)));
    }
    patterns
}

use crate::layers::fill::bucket::FillBucket;
use crate::layers::line::bucket::LineBucket;
use crate::layers::sort_by_sort_key;
use crate::layers::tessellator::Tessellator;

/// A feature the filter accepted. The feature itself is read from the source
/// layer again (see the file comment).
#[derive(Clone, Debug)]
pub(crate) struct PatternFeature {
    pub(crate) i: usize,
    pub(crate) sort_key: f32,
    patterns: PatternLayerMap,
}

impl PatternFeature {
    #[must_use]
    pub(crate) fn patterns(&self) -> &PatternLayerMap {
        &self.patterns
    }
}

/// The template arguments of a `PatternLayout` instantiation.
pub(crate) trait PatternLayoutSpec: Send + Sized + 'static {
    /// The layer type the layout lays out.
    type Type: StyleLayerType;
    type Bucket: Bucket;
    type Layout: Clone + Send + Sync;

    fn evaluate_layout(layer: &EvaluatedLayer<Self::Type>, parameters: &PropertyEvaluationParameters) -> Self::Layout;
    fn pattern_property(layer: &EvaluatedLayer<Self::Type>) -> &Evaluated<Image>;
    /// Whether the layer type draws only polygon features.
    const POLYGONS_ONLY: bool = false;
    /// Whether the layout of a group led by `leader` sorts its features by
    /// key (see the file comment).
    fn sorted(_leader: &EvaluatedLayer<Self::Type>) -> bool {
        false
    }
    /// The evaluated sort-key property of `layout`, if this layer type has one.
    fn sort_key_property(_layout: &Self::Layout) -> Option<&Evaluated<f32>> {
        None
    }
    /// The bucket of the layout, with no features yet.
    fn create_bucket(layout: &Self::Layout, cx: &BuildCx<'_, Self::Type>) -> Self::Bucket;
    /// Adds `feature`, the feature at `index`, with its `geometry` and the
    /// patterns of its layers, to `bucket`.
    fn add_feature(
        bucket: &mut Self::Bucket,
        cx: &BuildCx<'_, Self::Type>,
        index: usize,
        feature: &dyn GeometryTileFeature,
        geometry: &GeometryCollection,
        patterns: &PatternLayerMap,
        tessellator: &mut Tessellator,
    );
    /// Whether `bucket` has anything to draw.
    fn has_data(bucket: &Self::Bucket) -> bool;
    /// Records whether the layer `layer_id` draws a pattern that is an SDF
    /// image. The default does nothing.
    fn record_sdf_pattern(_bucket: &mut Self::Bucket, _layer_id: &str, _sdf: bool) {}
}

pub(crate) struct PatternLayout<S: PatternLayoutSpec> {
    pub(crate) features: Vec<PatternFeature>,
    pub(crate) layout: S::Layout,
}

impl<S: PatternLayoutSpec> Layout<S::Type> for PatternLayout<S> {
    type Bucket = S::Bucket;

    /// Whether a layer of the group has a pattern.
    fn needs_resources(group: &[Arc<EvaluatedLayer<S::Type>>]) -> bool {
        uses_pattern::<S>(group)
    }

    /// Selects the features and records the patterns they need.
    fn new(cx: &mut LayoutCx<'_, S::Type>) -> Result<Self, Error> {
        let group = cx.layers();
        let sorted = S::sorted(&group[0]);
        let tile_layer = cx.source_layer()?;
        let available_images = cx.available_images();
        let unavailable_images = cx.unavailable_images();
        let zoom = cx.zoom();
        let canonical = cx.tile().canonical;
        let world = cx.world();
        let layout = S::evaluate_layout(&group[0], &cx.parameters());
        let patterns = collect_patterns::<S>(group);
        let context = cx.filter_context();
        let selected = cx.select(&tile_layer, context).indexes(&tile_layer)?;
        let sort_key = if sorted { S::sort_key_property(&layout) } else { None };
        let features = select_pattern_features(
            &tile_layer,
            &selected,
            S::POLYGONS_ONLY,
            &patterns,
            available_images,
            unavailable_images,
            zoom,
            &canonical,
            world,
            sort_key,
            &mut |id| cx.need_image(id, ImageType::Pattern),
        )?;
        Ok(PatternLayout { features, layout })
    }

    fn build(self, cx: &mut BuildCx<'_, S::Type>) -> Result<Option<S::Bucket>, Error> {
        let pattern_positions = cx.pattern_positions();
        let source_layer = cx.source_layer()?;
        let patterns = collect_patterns::<S>(cx.layers());
        let mut bucket = S::create_bucket(&self.layout, cx);
        let mut sink = SpecBuildSink::<S> { bucket: &mut bucket, cx };
        build_pattern_features(&self.features, &source_layer, pattern_positions, &patterns, &mut sink)?;
        Ok(S::has_data(&bucket).then_some(bucket))
    }
}

trait BuildSink {
    fn record_sdf(&mut self, layer_id: &str, sdf: bool);
    fn add_feature(
        &mut self,
        index: usize,
        feature: &dyn GeometryTileFeature,
        geometries: &GeometryCollection,
        patterns: &PatternLayerMap,
        tessellator: &mut Tessellator,
    );
}

struct SpecBuildSink<'a, 'b, S: PatternLayoutSpec> {
    bucket: &'a mut S::Bucket,
    cx: &'a mut BuildCx<'b, S::Type>,
}

impl<S: PatternLayoutSpec> BuildSink for SpecBuildSink<'_, '_, S> {
    fn record_sdf(&mut self, layer_id: &str, sdf: bool) {
        S::record_sdf_pattern(self.bucket, layer_id, sdf);
    }

    fn add_feature(
        &mut self,
        index: usize,
        feature: &dyn GeometryTileFeature,
        geometries: &GeometryCollection,
        patterns: &PatternLayerMap,
        tessellator: &mut Tessellator,
    ) {
        self.cx.index(index, geometries);
        S::add_feature(self.bucket, self.cx, index, feature, geometries, patterns, tessellator);
    }
}

/// Shared non-generic feature selection and pattern dependency gathering for
/// [`PatternLayout::new`] and point layouts.
#[inline(never)]
#[expect(clippy::too_many_arguments, reason = "shared non-generic core of PatternLayout::new")]
pub(crate) fn select_pattern_features(
    tile_layer: &TileLayer<'_>,
    selected: &[usize],
    polygons_only: bool,
    patterns: &[(&str, &Evaluated<Image>)],
    available_images: &VecSet<String>,
    unavailable_images: &UnavailableImages,
    zoom: f64,
    canonical: &CanonicalTileID,
    world: &WorldMapping,
    sort_key_prop: Option<&Evaluated<f32>>,
    need_image: &mut dyn FnMut(&str),
) -> Result<Vec<PatternFeature>, Error> {
    let mut has_dynamic_pattern = false;
    for &(_, pattern_property) in patterns {
        if pattern_property.is_constant() {
            let constant_pattern = pattern_property.faded();
            if !constant_pattern.to.id().is_empty() {
                need_image(constant_pattern.to.id());
                need_image(constant_pattern.from.id());
            }
        } else {
            has_dynamic_pattern = true;
        }
    }

    let mut features = Vec::with_capacity(selected.len());
    let needs_feature = polygons_only || has_dynamic_pattern || sort_key_prop.is_some();
    for &i in selected {
        if !needs_feature {
            features.push(PatternFeature { i, sort_key: 0.0, patterns: PatternLayerMap::default() });
            continue;
        }
        let feature = tile_layer.feature(i)?;
        if polygons_only && feature.feature_type() != FeatureType::Polygon {
            continue;
        }
        let mut pattern_dependency_map = PatternLayerMap::default();
        if has_dynamic_pattern {
            for &(layer_id, pattern_property) in patterns {
                if !pattern_property.is_constant() {
                    let mut ids: [String; 3] = [String::new(), String::new(), String::new()];
                    for (slot, z) in ids.iter_mut().zip([zoom - 1.0, zoom, zoom + 1.0]) {
                        let pat = pattern_property.evaluate_faded(
                            &EvaluationContext::with_zoom_feature(z, Some(&feature))
                                .with_available_images(Some(available_images))
                                .with_unavailable_images(Some(unavailable_images))
                                .with_canonical_tile_id(Some(canonical))
                                .with_world(Some(world)),
                        );
                        if !pat.to.is_empty() {
                            need_image(pat.to.id());
                        }
                        *slot = pat.to.id().to_owned();
                    }
                    let [min, mid, max] = ids;
                    if !pattern_dependency_map.contains_key(layer_id) {
                        pattern_dependency_map.insert(layer_id.to_owned(), PatternDependency { min, mid, max });
                    }
                }
            }
        }

        let sort_key = sort_key_prop.map_or(0.0, |prop| {
            prop.evaluate(
                &EvaluationContext::with_zoom_feature(zoom, Some(&feature))
                    .with_canonical_tile_id(Some(canonical))
                    .with_world(Some(world)),
            )
        });
        features.push(PatternFeature { i, sort_key, patterns: pattern_dependency_map });
    }
    if sort_key_prop.is_some() {
        sort_by_sort_key(&mut features, |f| f.sort_key);
    }

    Ok(features)
}

/// Shared non-generic feature iteration and SDF pattern recording for
/// [`PatternLayout::build`].
#[inline(never)]
fn build_pattern_features(
    features: &[PatternFeature],
    source_layer: &TileLayer<'_>,
    pattern_positions: &ImagePositions,
    patterns: &[(&str, &Evaluated<Image>)],
    sink: &mut dyn BuildSink,
) -> Result<(), Error> {
    let record = |sink: &mut dyn BuildSink, layer_id: &str, image_id: &str| {
        if let Some(position) = pattern_positions.get(image_id) {
            sink.record_sdf(layer_id, position.sdf);
        }
    };

    for &(layer_id, pattern_property) in patterns {
        if pattern_property.is_constant() {
            let pattern = pattern_property.faded();
            record(sink, layer_id, pattern.from.id());
            record(sink, layer_id, pattern.to.id());
        }
    }

    Tessellator::with_shared(|tessellator| {
        for pattern_feature in features {
            let i = pattern_feature.i;
            let feature = source_layer.feature(i)?;
            let patterns = pattern_feature.patterns();
            let geometries = feature.geometry()?;

            for (layer_id, pattern) in patterns {
                record(sink, layer_id, &pattern.min);
                record(sink, layer_id, &pattern.mid);
                record(sink, layer_id, &pattern.max);
            }

            sink.add_feature(i, &feature, &geometries, patterns, tessellator);
        }
        Ok(())
    })
}

pub(crate) struct FillLayoutSpec;

impl PatternLayoutSpec for FillLayoutSpec {
    type Type = Fill;
    type Bucket = FillBucket;
    type Layout = FillLayoutProperties<PossiblyEvaluated>;

    fn evaluate_layout(layer: &EvaluatedLayer<Fill>, parameters: &PropertyEvaluationParameters) -> Self::Layout {
        layer.style.layout.evaluate(parameters)
    }
    fn pattern_property(layer: &EvaluatedLayer<Fill>) -> &Evaluated<Image> {
        &layer.paint.fill_pattern
    }
    /// Whether the leader's unevaluated layout sets `fill-sort-key`.
    fn sorted(leader: &EvaluatedLayer<Fill>) -> bool {
        !leader.style.layout.fill_sort_key.is_undefined()
    }
    fn sort_key_property(layout: &Self::Layout) -> Option<&Evaluated<f32>> {
        Some(&layout.fill_sort_key)
    }
    fn create_bucket(_layout: &Self::Layout, cx: &BuildCx<'_, Fill>) -> FillBucket {
        // Layers that differ in whether they round lay out apart.
        let rounds_corners = cx.layers().first().is_some_and(|leader| rounds_corners(&leader.style));
        FillBucket::new(cx.binders(), cx.subdivision_granularity(), rounds_corners)
    }
    fn add_feature(
        bucket: &mut FillBucket,
        cx: &BuildCx<'_, Fill>,
        index: usize,
        feature: &dyn GeometryTileFeature,
        geometry: &GeometryCollection,
        patterns: &PatternLayerMap,
        tessellator: &mut Tessellator,
    ) {
        bucket.add_geometry(geometry, cx.canonical(), tessellator);
        let length = bucket.vertices.len();
        cx.populate(&mut bucket.paint_property_binders, index, feature, length, None, Some(patterns));
    }
    fn has_data(bucket: &FillBucket) -> bool {
        bucket.has_data()
    }
    fn record_sdf_pattern(bucket: &mut FillBucket, layer_id: &str, sdf: bool) {
        bucket.record_sdf_pattern(layer_id, sdf);
    }
}

pub(crate) struct LineLayoutSpec;

impl PatternLayoutSpec for LineLayoutSpec {
    type Type = Line;
    type Bucket = LineBucket;
    type Layout = LineLayoutProperties<PossiblyEvaluated>;

    fn evaluate_layout(layer: &EvaluatedLayer<Line>, parameters: &PropertyEvaluationParameters) -> Self::Layout {
        layer.style.layout.evaluate(parameters)
    }
    fn pattern_property(layer: &EvaluatedLayer<Line>) -> &Evaluated<Image> {
        &layer.paint.line_pattern
    }
    /// Whether the leader's unevaluated layout sets `line-sort-key`.
    fn sorted(leader: &EvaluatedLayer<Line>) -> bool {
        !leader.style.layout.line_sort_key.is_undefined()
    }
    fn sort_key_property(layout: &Self::Layout) -> Option<&Evaluated<f32>> {
        Some(&layout.line_sort_key)
    }
    fn create_bucket(layout: &Self::Layout, cx: &BuildCx<'_, Line>) -> LineBucket {
        LineBucket::new(layout.clone(), cx.binders(), cx.tile(), cx.subdivision_granularity())
    }
    fn add_feature(
        bucket: &mut LineBucket,
        cx: &BuildCx<'_, Line>,
        index: usize,
        feature: &dyn GeometryTileFeature,
        geometry: &GeometryCollection,
        patterns: &PatternLayerMap,
        tessellator: &mut Tessellator,
    ) {
        bucket.add_geometry(geometry, feature, cx.canonical(), cx.world(), tessellator);
        let length = bucket.vertices.len();
        cx.populate(&mut bucket.paint_property_binders, index, feature, length, None, Some(patterns));
    }
    fn has_data(bucket: &LineBucket) -> bool {
        bucket.has_data()
    }
}

/// Whether a layer of `group` uses its `*-pattern` property, so that the
/// group's layout needs images.
pub(crate) fn uses_pattern<S: PatternLayoutSpec>(group: &[Arc<EvaluatedLayer<S::Type>>]) -> bool {
    group.iter().any(|layer_properties| {
        let pattern_property = S::pattern_property(layer_properties);
        !pattern_property.is_constant() || !pattern_property.faded().to.id().is_empty()
    })
}
