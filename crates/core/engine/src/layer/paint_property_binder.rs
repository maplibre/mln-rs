// The binders of a layer's data-driven paint properties, which write each
// feature's values into the vertices its draws read: `PaintPropertyBinder<T>`
// for a constant, source or composite function, and
// `CrossFadedPaintPropertyBinder<T>` for the cross-faded (pattern) ones.
// `paint_property_binders!` declares a layer type's set of them.
//
// The binders write into the bucket's `InterleavedVertexBuffer`, which is
// passed in, in the vertices' in-memory layout (native-endian floats and
// u16s), so the buffer is the GPU vertex data as it uploads.

use std::sync::Arc;

use mln_gfx::gfx_types::AttributeDataType;
use mln_style::color::Color;
use mln_style::crs::WorldMapping;
use mln_style::expression::{Dependency, EvaluationContext, Image, Value, ValueConverter};
use mln_style::feature::GeometryTileFeature;
use mln_style::hash::HashMap;
use mln_style::property::evaluated::{Evaluated, Faded};
use mln_style::property::expression::{PropertyExpression, PropertyExpressionBase};
use mln_style::range::Range;
use mln_style::tile_id::CanonicalTileID;
use mln_style::types::Rotation;

use crate::draw::vertex::{VertexAttribute, VertexBinding};
use crate::draw::vertex_attribute::Uniforms;
use crate::draw::vertices::VertexBuffer;
use crate::layer::bucket_geometry::GeometryVec;
use crate::layer::paint_property_statistics::{PaintPropertyStatistics, StatisticValue};
use crate::text::atlas::ImagePositions;
use crate::tile::TileLayer;
use crate::tile::feature::feature_id_to_string;

/// Maps vertex range to feature index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, mln_wire::Wire)]
pub(crate) struct FeatureVertexRange {
    pub(crate) feature_index: usize,
    pub(crate) start: usize,
    pub(crate) end: usize,
}

/// The vertex ranges of each feature, by id, of a binder whose values depend
/// on feature state. A layout adds features in tile order, not id order. It
/// is written in id order (`mln_wire::sorted`), so that a bucket always
/// encodes to the same bytes.
pub(crate) type FeatureVertexRangeMap = HashMap<String, Vec<FeatureVertexRange>>;

/// The data-driven attribute values of all the binders of one
/// `paint_property_binders!` struct, one interleaved vertex per layout
/// vertex.
#[derive(Clone, Debug, Default, PartialEq, mln_wire::Wire)]
#[wire(default)]
pub struct InterleavedVertexBuffer {
    pub stride: usize,
    pub vertex_count: usize,
    pub shared_vertex_vector: GeometryVec<u8>,
}

impl InterleavedVertexBuffer {
    /// Writes `value` at `offset` in each of the vertices `indexes`.
    pub fn fill(&mut self, indexes: std::ops::Range<usize>, offset: usize, value: &[u8]) {
        // Taking the vertices copies a worker's buffer into wasm memory.
        if indexes.is_empty() {
            return;
        }
        let stride = self.stride;
        let data = self.shared_vertex_vector.get_mut();
        for index in indexes {
            let start = stride * index + offset;
            debug_assert!(start + value.len() <= data.len());
            data[start..start + value.len()].copy_from_slice(value);
        }
    }

    /// Appends a field of `size` bytes, aligned to `alignment`, to the vertex
    /// format and returns its offset.
    pub fn extend_vertex_format(&mut self, size: usize, alignment: usize) -> usize {
        let mut offset = self.stride & (alignment - 1);
        if offset != 0 {
            offset = alignment - offset;
        }

        let vertex_offset = self.stride + offset;
        self.stride += size + offset;

        vertex_offset
    }

    /// Grows the underlying vertex byte vector for `length` total vertices.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    #[doc(hidden)]
    pub fn begin_populate(&mut self, length: usize) {
        let added = (length - self.vertex_count) * self.stride;
        let data = self.shared_vertex_vector.get_mut();
        data.resize(data.len() + added, 0);
    }

    /// Advances `vertex_count` to `length` after populating a feature's vertices.
    #[doc(hidden)]
    pub fn end_populate(&mut self, length: usize) {
        self.vertex_count += length - self.vertex_count;
    }
}

/// The value types of data-driven paint properties with a single attribute
/// (`float` and `Color` in circle, fill and line): the attribute's value of
/// a value ([`attribute_value`](Self::attribute_value)), and its type.
pub trait BinderValue: Clone + Default + ValueConverter + StatisticValue + std::fmt::Debug {
    /// The number of floats `attribute_value` uses.
    const DIMENSIONS: usize;
    /// The attribute's type for a value that doesn't change with the zoom.
    const BASE_DATA_TYPE: AttributeDataType;
    /// The attribute's type for a value interpolated between two zooms.
    const INTERPOLATED_DATA_TYPE: AttributeDataType;

    /// The attribute's floats; only the first `DIMENSIONS` entries are used.
    fn attribute_value(&self) -> [f32; 2];

    /// The attribute values of a property that the shader interpolates between
    /// `min` and `max`, its values at the zoom stops: `min`'s, then `max`'s, in
    /// the first `2 * DIMENSIONS` floats.
    fn zoom_stop_values(min: &Self, max: &Self) -> [f32; 4] {
        let mut values = [0.0; 4];
        values[..Self::DIMENSIONS].copy_from_slice(&min.attribute_value()[..Self::DIMENSIONS]);
        values[Self::DIMENSIONS..2 * Self::DIMENSIONS].copy_from_slice(&max.attribute_value()[..Self::DIMENSIONS]);
        values
    }
}

impl BinderValue for f32 {
    const DIMENSIONS: usize = 1;
    const BASE_DATA_TYPE: AttributeDataType = AttributeDataType::Float;
    const INTERPOLATED_DATA_TYPE: AttributeDataType = AttributeDataType::Float2;

    fn attribute_value(&self) -> [f32; 2] {
        [*self, 0.0]
    }
}

/// Packs two values into a `u16`: `a as u16 * 256 + b as u16`, computed as an
/// `i32` and truncated.
fn pack_uint8_pair(a: f32, b: f32) -> u16 {
    (i32::from(a as u16) * 256 + i32::from(b as u16)) as u16
}

impl BinderValue for Color {
    const DIMENSIONS: usize = 2;
    const BASE_DATA_TYPE: AttributeDataType = AttributeDataType::Float2;
    const INTERPOLATED_DATA_TYPE: AttributeDataType = AttributeDataType::Float4;

    /// Encode a four-component color value into a pair of floats, with 8
    /// bits for each component: for each float we use the upper 8 bits for
    /// one component (e.g. (color.r * 255) * 256), and the lower 8 for
    /// another.
    ///
    /// Also note that colors come in as floats 0..1, so we scale by 255.
    fn attribute_value(&self) -> [f32; 2] {
        let [r, g, b, a] = self.to_premultiplied();
        [f32::from(pack_uint8_pair(255.0 * r, 255.0 * g)), f32::from(pack_uint8_pair(255.0 * b, 255.0 * a))]
    }
}

impl BinderValue for [f32; 2] {
    const DIMENSIONS: usize = 2;
    const BASE_DATA_TYPE: AttributeDataType = AttributeDataType::Float2;
    const INTERPOLATED_DATA_TYPE: AttributeDataType = AttributeDataType::Float4;

    fn attribute_value(&self) -> [f32; 2] {
        *self
    }
}

impl BinderValue for Rotation {
    const DIMENSIONS: usize = 1;
    const BASE_DATA_TYPE: AttributeDataType = AttributeDataType::Float;
    const INTERPOLATED_DATA_TYPE: AttributeDataType = AttributeDataType::Float2;

    fn attribute_value(&self) -> [f32; 2] {
        [self.angle() as f32, 0.0]
    }

    fn zoom_stop_values(min: &Self, max: &Self) -> [f32; 4] {
        let a = min.angle() as f32;
        let mut b = max.angle() as f32;
        let diff = b - a;
        if diff > 180.0 {
            b -= 360.0;
        } else if diff < -180.0 {
            b += 360.0;
        }
        [a, b, 0.0, 0.0]
    }
}

impl BinderValue for bool {
    const DIMENSIONS: usize = 1;
    const BASE_DATA_TYPE: AttributeDataType = AttributeDataType::Float;
    const INTERPOLATED_DATA_TYPE: AttributeDataType = AttributeDataType::Float2;

    fn attribute_value(&self) -> [f32; 2] {
        [if *self { 1.0 } else { 0.0 }, 0.0]
    }
}

/// The attribute values of a property that the shader interpolates between
/// `min` and `max`, its values at the zoom stops: `min`'s, then `max`'s, in
/// the first `2 * T::DIMENSIONS` floats.
fn zoom_stop_values<T: BinderValue>(min: &T, max: &T) -> [f32; 4] {
    T::zoom_stop_values(min, max)
}

/// Non-generic state of a data-driven (source or composite) paint property
/// binder, boxed so constant binders stay compact and wire/clone/drop code is
/// compiled once instead of per binder value type.
#[derive(Debug, mln_wire::Wire)]
pub(crate) struct FunctionBinder {
    expression: Arc<PropertyExpressionBase>,
    zoom_range: Option<Range<f32>>,
    #[wire(with = "mln_wire::sorted::map")]
    feature_map: FeatureVertexRangeMap,
    vertex_data: InterleavedVertexData,
}

impl Clone for FunctionBinder {
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn clone(&self) -> Self {
        Self {
            expression: Arc::clone(&self.expression),
            zoom_range: self.zoom_range,
            feature_map: self.feature_map.clone(),
            vertex_data: self.vertex_data.clone(),
        }
    }
}

type BinderEvalFn<'a> =
    dyn FnMut(&PropertyExpressionBase, Option<Range<f32>>, &EvaluationContext<'_>, &mut [f32; 4]) -> usize + 'a;

impl FunctionBinder {
    fn new(expression: Arc<PropertyExpressionBase>, zoom: f32) -> Self {
        let zoom_range = (!expression.is_zoom_constant()).then(|| Range::new(zoom, zoom + 1.0));
        FunctionBinder {
            expression,
            zoom_range,
            feature_map: FeatureVertexRangeMap::default(),
            vertex_data: InterleavedVertexData::Uninitialized,
        }
    }

    #[inline(never)]
    fn interpolation_factor(&self, current_zoom: f32) -> f32 {
        let Some(zoom_range) = self.zoom_range else {
            return 0.0;
        };
        let possibly_rounded_zoom =
            if self.expression.use_integer_zoom() { current_zoom.floor() } else { current_zoom };
        let zoom_range = Range::new(f64::from(zoom_range.min), f64::from(zoom_range.max));
        let t = self.expression.interpolation_factor(zoom_range, f64::from(possibly_rounded_zoom));
        mln_style::math::fmaxf(0.0, mln_style::math::fminf(1.0, t))
    }

    #[inline(never)]
    fn record_feature_state(&mut self, feature: &dyn GeometryTileFeature, index: usize, start: usize, end: usize) {
        if self.expression.expression().has(Dependency::FEATURE_STATE)
            && let Some(id_str) = feature_id_to_string(&feature.id())
        {
            self.feature_map.entry(id_str).or_default().push(FeatureVertexRange { feature_index: index, start, end });
        }
    }

    #[inline(never)]
    fn set_interleaved(&mut self, buffer: &mut InterleavedVertexBuffer, size: usize) {
        let new_vertex_offset = buffer.extend_vertex_format(size, align_of::<f32>());
        if matches!(self.vertex_data, InterleavedVertexData::Uninitialized) {
            self.vertex_data = InterleavedVertexData::Interleaved { offset: new_vertex_offset };
        }
    }

    #[inline(never)]
    fn for_each_feature_state(
        &self,
        states: &crate::layer::bucket::FeatureStates,
        layer: &TileLayer<'_>,
        f: &mut dyn FnMut(usize, &FeatureVertexRange, &dyn GeometryTileFeature, &mln_style::feature::FeatureState),
    ) {
        let Some(vertex_offset) = self.vertex_data.offset() else {
            return;
        };
        for (id, state) in states {
            let Some(positions) = self.feature_map.get(id) else {
                continue;
            };
            for pos in positions {
                // The worker read the feature from the same data, so it
                // can be read again.
                let Ok(feature) = layer.feature(pos.feature_index) else {
                    continue;
                };
                f(vertex_offset, pos, &feature, state);
            }
        }
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn populate_with(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        inputs: &EvaluationContext<'_>,
        eval: &mut BinderEvalFn<'_>,
    ) {
        let Some(vertex_offset) = self.vertex_data.offset() else {
            return;
        };
        let elements = buffer.vertex_count;
        let ctx = EvaluationContext { feature: Some(feature), ..*inputs };
        let mut vals = [0.0f32; 4];
        let count = eval(&self.expression, self.zoom_range, &ctx, &mut vals);
        buffer.fill(elements..length, vertex_offset, bytemuck::cast_slice(&vals[..count]));
        self.record_feature_state(feature, index, elements, length);
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn update_with(
        &self,
        buffer: &mut InterleavedVertexBuffer,
        states: &crate::layer::bucket::FeatureStates,
        layer: &TileLayer<'_>,
        eval: &mut BinderEvalFn<'_>,
    ) {
        self.for_each_feature_state(states, layer, &mut |vertex_offset, pos, feature, state| {
            let ctx = EvaluationContext::from_feature(Some(feature)).with_feature_state(Some(state));
            let mut vals = [0.0f32; 4];
            let count = eval(&self.expression, self.zoom_range, &ctx, &mut vals);
            buffer.fill(pos.start..pos.end, vertex_offset, bytemuck::cast_slice(&vals[..count]));
        });
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn attribute(&self, base: AttributeDataType, interpolated: AttributeDataType) -> Option<(AttributeDataType, u32)> {
        let vertex_offset = self.vertex_data.offset()?;
        let data_type = if self.zoom_range.is_some() { interpolated } else { base };
        Some((data_type, vertex_offset as u32))
    }

    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn depends_on_feature_state(&self) -> bool {
        self.expression.expression().has(Dependency::FEATURE_STATE)
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn binder_eval_context<'a>(
    canonical: &'a CanonicalTileID,
    world: &'a WorldMapping,
    formatted_section: &'a Value,
) -> EvaluationContext<'a> {
    EvaluationContext::default()
        .with_formatted_section(Some(formatted_section))
        .with_canonical_tile_id(Some(canonical))
        .with_world(Some(world))
}

/// The data of a `PaintPropertyBinder` subclass.
#[derive(Clone, Debug, mln_wire::Wire)]
pub(crate) enum PaintPropertyBinderKind<T> {
    Constant { constant: T },
    Function { default_value: T, function: Box<FunctionBinder> },
}

/// Where a binder's values are in the interleaved vertex: not yet placed,
/// or at a byte offset.
#[derive(Clone, Debug, mln_wire::Wire, PartialEq, Eq)]
pub enum InterleavedVertexData {
    Uninitialized,
    Interleaved { offset: usize },
}

impl InterleavedVertexData {
    /// The byte offset of the values, once they are placed.
    #[must_use]
    pub fn offset(&self) -> Option<usize> {
        match self {
            Self::Uninitialized => None,
            Self::Interleaved { offset } => Some(*offset),
        }
    }
}

impl<T> PaintPropertyBinderKind<T> {
    fn vertex_offset(&self) -> Option<usize> {
        match self {
            Self::Constant { .. } => None,
            Self::Function { function, .. } => function.vertex_data.offset(),
        }
    }
}

#[cfg_attr(target_arch = "wasm32", inline(never))]
fn eval_binder_value<T: BinderValue>(
    expression: &PropertyExpressionBase,
    zoom_range: Option<Range<f32>>,
    default_value: &T,
    statistics: &mut PaintPropertyStatistics<T>,
    inputs: &EvaluationContext<'_>,
    out: &mut [f32; 4],
) -> usize {
    match zoom_range {
        None => {
            let evaluated = T::evaluate_property(expression, inputs, default_value.clone());
            statistics.add(&evaluated);
            let value = evaluated.attribute_value();
            out[..T::DIMENSIONS].copy_from_slice(&value[..T::DIMENSIONS]);
            T::DIMENSIONS
        }
        Some(zoom_range) => {
            let at = |zoom: f32| EvaluationContext { zoom: Some(f64::from(zoom)), ..*inputs };
            let min = T::evaluate_property(expression, &at(zoom_range.min), default_value.clone());
            let max = T::evaluate_property(expression, &at(zoom_range.max), default_value.clone());
            statistics.add(&min);
            statistics.add(&max);
            *out = zoom_stop_values(&min, &max);
            2 * T::DIMENSIONS
        }
    }
}

/// The binder of a data-driven paint property of a single attribute: its
/// constant, or each feature's value, or each feature's values at the two
/// zooms its expression interpolates between, in the bucket's interleaved
/// vertices, with their statistics.
#[derive(Clone, Debug, mln_wire::Wire)]
pub struct PaintPropertyBinder<T> {
    pub(crate) kind: PaintPropertyBinderKind<T>,
    pub statistics: PaintPropertyStatistics<T>,
}

impl<T: Default> Default for PaintPropertyBinder<T> {
    fn default() -> Self {
        PaintPropertyBinder {
            kind: PaintPropertyBinderKind::Constant { constant: T::default() },
            statistics: PaintPropertyStatistics::default(),
        }
    }
}

impl<T: BinderValue> PaintPropertyBinder<T> {
    /// The binder of `value`, a property evaluated for a tile at `zoom`.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub fn create(value: &Evaluated<T>, zoom: f32) -> Self {
        let kind = match value {
            Evaluated::Constant(constant) | Evaluated::CrossFaded(Faded { to: constant, .. }) => {
                PaintPropertyBinderKind::Constant { constant: constant.clone() }
            }
            Evaluated::PerFeature { expression, default } => PaintPropertyBinderKind::Function {
                default_value: default.clone(),
                function: Box::new(FunctionBinder::new(Arc::clone(expression.as_arc()), zoom)),
            },
        };
        PaintPropertyBinder { kind, statistics: PaintPropertyStatistics::default() }
    }

    /// The size in bytes of the zoom-interpolated vertex: `2 * DIMENSIONS`
    /// floats.
    fn zoom_interpolated_size() -> usize {
        2 * T::DIMENSIONS * 4
    }

    /// Adds the binder's zoom-interpolated vertex to the vertex format. The
    /// constant binder has no vertex data and does nothing.
    ///
    /// A source function writes only its first `DIMENSIONS` floats and its
    /// attribute reads only those, but it keeps room for both zoom stops:
    /// the shaders that pull paint values from the vertices by offset (fill
    /// outlines, fill-extrusion walls) read `2 * DIMENSIONS` floats of
    /// every property and mix them by the property's interpolation factor,
    /// which is 0 for a source function, so the unused floats must be there
    /// and finite.
    pub(crate) fn set_interleaved_buffer(&mut self, buffer: &mut InterleavedVertexBuffer) {
        if let PaintPropertyBinderKind::Function { function, .. } = &mut self.kind {
            function.set_interleaved(buffer, Self::zoom_interpolated_size());
        }
    }

    pub(crate) fn vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize {
        if self.kind.vertex_offset().is_some() { buffer.vertex_count } else { 0 }
    }

    /// Writes the values of `feature`, the feature at `index`, into
    /// `buffer` for the vertices up to `length`, evaluated with the feature
    /// and `inputs`: its tile and world and the formatted section of its
    /// text.
    pub(crate) fn populate_vertex_vector(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        inputs: &EvaluationContext<'_>,
    ) {
        let Self { kind, statistics } = self;
        let PaintPropertyBinderKind::Function { default_value, function } = kind else {
            return;
        };
        function.populate_with(buffer, feature, length, index, inputs, &mut |expr, zoom_range, ctx, out| {
            eval_binder_value(expr, zoom_range, default_value, statistics, ctx, out)
        });
    }

    pub(crate) fn update_vertex_vectors(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        states: &crate::layer::bucket::FeatureStates,
        layer: &TileLayer<'_>,
    ) {
        let Self { kind, statistics } = self;
        let PaintPropertyBinderKind::Function { default_value, function } = kind else {
            return;
        };
        function.update_with(buffer, states, layer, &mut |expr, zoom_range, ctx, out| {
            eval_binder_value(expr, zoom_range, default_value, statistics, ctx, out)
        });
    }

    /// The factor that interpolates between the vertex's two zoom stops; 0
    /// unless the binder is a composite function.
    pub fn interpolation_factor(&self, current_zoom: f32) -> f32 {
        match &self.kind {
            PaintPropertyBinderKind::Constant { .. } => 0.0,
            PaintPropertyBinderKind::Function { function, .. } => function.interpolation_factor(current_zoom),
        }
    }

    /// Where the property's attribute reads its values in `shared`, the
    /// vertices of `buffer`; `None` without values.
    pub(crate) fn apply_paint_property(&self, _buffer: &InterleavedVertexBuffer) -> Option<(AttributeDataType, u32)> {
        match &self.kind {
            PaintPropertyBinderKind::Constant { .. } => None,
            PaintPropertyBinderKind::Function { function, .. } => {
                function.attribute(T::BASE_DATA_TYPE, T::INTERPOLATED_DATA_TYPE)
            }
        }
    }
}

/// Paint binder for a data-driven dynamic `Enum` property, mapping evaluated
/// string variant labels to 0-based `f32` indices (`Float`, or `Float2` when
/// zoom-dependent).
#[derive(Clone, Debug, mln_wire::Wire)]
pub struct EnumPaintPropertyBinder {
    kind: PaintPropertyBinderKind<String>,
    variants: Vec<String>,
    default_index: u32,
}

impl EnumPaintPropertyBinder {
    /// Creates an enum binder for `value` at tile `zoom`.
    #[must_use]
    pub fn create(value: &Evaluated<String>, zoom: f32, variants: &[&str], default_index: u32) -> Self {
        let kind = match value {
            Evaluated::Constant(constant) | Evaluated::CrossFaded(Faded { to: constant, .. }) => {
                PaintPropertyBinderKind::Constant { constant: constant.clone() }
            }
            Evaluated::PerFeature { expression, default } => PaintPropertyBinderKind::Function {
                default_value: default.clone(),
                function: Box::new(FunctionBinder::new(Arc::clone(expression.as_arc()), zoom)),
            },
        };
        Self { kind, variants: variants.iter().map(|s| (*s).to_owned()).collect(), default_index }
    }

    /// Zoom interpolation factor; 0 unless this is a composite expression.
    #[must_use]
    pub fn interpolation_factor(&self, current_zoom: f32) -> f32 {
        match &self.kind {
            PaintPropertyBinderKind::Constant { .. } => 0.0,
            PaintPropertyBinderKind::Function { function, .. } => function.interpolation_factor(current_zoom),
        }
    }
    fn eval_enum(
        variants: &[String],
        default_index: u32,
        expression: &PropertyExpressionBase,
        zoom_range: Option<Range<f32>>,
        default_value: &str,
        inputs: &EvaluationContext<'_>,
        out: &mut [f32; 4],
    ) -> usize {
        let resolve = |label: &str| variants.iter().position(|v| v == label).map_or(default_index, |i| i as u32) as f32;
        match zoom_range {
            None => {
                let evaluated = String::evaluate_property(expression, inputs, default_value.to_owned());
                out[0] = resolve(&evaluated);
                1
            }
            Some(zoom_range) => {
                let at = |zoom: f32| EvaluationContext { zoom: Some(f64::from(zoom)), ..*inputs };
                let min = String::evaluate_property(expression, &at(zoom_range.min), default_value.to_owned());
                let max = String::evaluate_property(expression, &at(zoom_range.max), default_value.to_owned());
                out[0] = resolve(&min);
                out[1] = resolve(&max);
                2
            }
        }
    }
}

impl PaintPropertyBinderBase for EnumPaintPropertyBinder {
    fn set_interleaved(&mut self, buffer: &mut InterleavedVertexBuffer) {
        if let PaintPropertyBinderKind::Function { function, .. } = &mut self.kind {
            let size = if function.zoom_range.is_some() { 2 * size_of::<f32>() } else { size_of::<f32>() };
            function.set_interleaved(buffer, size);
        }
    }

    fn populate(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        _pattern_positions: &ImagePositions,
        _pattern_dependencies: Option<&PatternDependency>,
        canonical: &CanonicalTileID,
        world: &WorldMapping,
        formatted_section: &Value,
    ) {
        let Self { kind, variants, default_index } = self;
        let PaintPropertyBinderKind::Function { default_value, function } = kind else {
            return;
        };
        let inputs = binder_eval_context(canonical, world, formatted_section);
        function.populate_with(buffer, feature, length, index, &inputs, &mut |expr, zoom_range, ctx, out| {
            Self::eval_enum(variants, *default_index, expr, zoom_range, default_value, ctx, out)
        });
    }

    fn update_vectors(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        states: &crate::layer::bucket::FeatureStates,
        layer: &TileLayer<'_>,
    ) {
        let Self { kind, variants, default_index } = self;
        let PaintPropertyBinderKind::Function { default_value, function } = kind else {
            return;
        };
        function.update_with(buffer, states, layer, &mut |expr, zoom_range, ctx, out| {
            Self::eval_enum(variants, *default_index, expr, zoom_range, default_value, ctx, out)
        });
    }

    fn depends_on_feature_state(&self) -> bool {
        match &self.kind {
            PaintPropertyBinderKind::Constant { .. } => false,
            PaintPropertyBinderKind::Function { function, .. } => function.depends_on_feature_state(),
        }
    }

    fn binder_vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize {
        if self.kind.vertex_offset().is_some() { buffer.vertex_count } else { 0 }
    }

    fn attribute(&self, _buffer: &InterleavedVertexBuffer, _index: usize) -> Option<(AttributeDataType, u32)> {
        match &self.kind {
            PaintPropertyBinderKind::Constant { .. } => None,
            PaintPropertyBinderKind::Function { function, .. } => {
                function.attribute(AttributeDataType::Float, AttributeDataType::Float2)
            }
        }
    }
}

/// The data of a cross-faded `PaintPropertyBinder` subclass.
#[derive(Clone, Debug, mln_wire::Wire)]
pub(crate) enum CrossFadedPaintPropertyBinderKind<T> {
    Constant {
        constant: Faded<T>,
    },
    Composite {
        expression: PropertyExpression<T>,
        default_value: T,
        zoom_range: Range<f32>,
        vertex_data: InterleavedVertexData,
        /// The number of vertices `populate_vertex_vector` has written. It
        /// lags the buffer's count when a feature's patterns are missing,
        /// so the next feature's pattern also covers those vertices.
        #[wire(skip)]
        populated_count: usize,
    },
}

impl<T> CrossFadedPaintPropertyBinderKind<T> {
    fn vertex_offset(&self) -> Option<usize> {
        match self {
            Self::Constant { .. } => None,
            Self::Composite { vertex_data, .. } => vertex_data.offset(),
        }
    }
}

/// The binder of a `*-pattern` property. A feature's vertex holds its image's
/// place in the atlas, four `u16`s that both the from and the to attributes
/// read, then the image's pixel ratio, an `f32`, which a third attribute reads
/// where the layer's shaders size the pattern by it.
#[derive(Clone, Debug, mln_wire::Wire)]
pub struct CrossFadedPaintPropertyBinder<T> {
    pub(crate) kind: CrossFadedPaintPropertyBinderKind<T>,
}

impl<T: Default> Default for CrossFadedPaintPropertyBinder<T> {
    fn default() -> Self {
        CrossFadedPaintPropertyBinder {
            kind: CrossFadedPaintPropertyBinderKind::Constant {
                constant: Faded { from: T::default(), to: T::default() },
            },
        }
    }
}

/// The size of a pattern vertex: the image's four `u16`s, then its pixel
/// ratio.
const PATTERN_VERTEX_SIZE: usize = PATTERN_PIXEL_RATIO_OFFSET + size_of::<f32>();

/// Where a pattern vertex holds its image's pixel ratio.
const PATTERN_PIXEL_RATIO_OFFSET: usize = 4 * size_of::<u16>();

/// A pattern vertex of `tlbr`, an image's place in its atlas, and its
/// `pixel_ratio`.
fn pattern_vertex(tlbr: [u16; 4], pixel_ratio: f32) -> [u8; PATTERN_VERTEX_SIZE] {
    let mut vertex = [0; PATTERN_VERTEX_SIZE];
    vertex[..PATTERN_PIXEL_RATIO_OFFSET].copy_from_slice(bytemuck::cast_slice(&tlbr));
    vertex[PATTERN_PIXEL_RATIO_OFFSET..].copy_from_slice(&pixel_ratio.to_ne_bytes());
    vertex
}

impl CrossFadedPaintPropertyBinder<Image> {
    /// The binder of `value`, a pattern property evaluated for a tile at
    /// `zoom`.
    #[must_use]
    pub fn create(value: &Evaluated<Image>, zoom: f32) -> Self {
        let kind = match value {
            Evaluated::Constant(constant) => CrossFadedPaintPropertyBinderKind::Constant {
                constant: Faded { from: constant.clone(), to: constant.clone() },
            },
            Evaluated::CrossFaded(constant) => {
                CrossFadedPaintPropertyBinderKind::Constant { constant: constant.clone() }
            }
            Evaluated::PerFeature { expression, default } => CrossFadedPaintPropertyBinderKind::Composite {
                expression: expression.clone(),
                default_value: default.clone(),
                zoom_range: Range::new(zoom, zoom + 1.0),
                vertex_data: InterleavedVertexData::Uninitialized,
                populated_count: 0,
            },
        };
        CrossFadedPaintPropertyBinder { kind }
    }

    /// Adds the binder's vertex data to the vertex format; only the composite
    /// binder has any.
    pub(crate) fn set_interleaved_buffer(&mut self, buffer: &mut InterleavedVertexBuffer) {
        let CrossFadedPaintPropertyBinderKind::Composite { vertex_data, .. } = &mut self.kind else {
            return;
        };
        let new_vertex_offset = buffer.extend_vertex_format(PATTERN_VERTEX_SIZE, align_of::<f32>());
        if matches!(vertex_data, InterleavedVertexData::Uninitialized) {
            *vertex_data = InterleavedVertexData::Interleaved { offset: new_vertex_offset };
        }
    }

    pub(crate) fn vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize {
        if self.kind.vertex_offset().is_some() { buffer.vertex_count } else { 0 }
    }

    pub(crate) fn populate_vertex_vector(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        length: usize,
        pattern_positions: &ImagePositions,
        pattern_dependencies: Option<&PatternDependency>,
    ) {
        let CrossFadedPaintPropertyBinderKind::Composite { populated_count, vertex_data, .. } = &mut self.kind else {
            return;
        };
        let InterleavedVertexData::Interleaved { offset: vertex_offset } = vertex_data else {
            return;
        };
        match pattern_dependencies {
            Some(dependencies) if !dependencies.mid.is_empty() => {
                if !pattern_positions.is_empty() {
                    // Only the middle pattern reaches the GPU, but a feature
                    // needs all three.
                    let (Some(_), Some(image_mid), Some(_)) = (
                        pattern_positions.get(&dependencies.min),
                        pattern_positions.get(&dependencies.mid),
                        pattern_positions.get(&dependencies.max),
                    ) else {
                        return;
                    };

                    let vertex = pattern_vertex(image_mid.tlbr(), image_mid.pixel_ratio);
                    buffer.fill(*populated_count..length, *vertex_offset, &vertex);
                    *populated_count = (*populated_count).max(length);
                }
            }
            _ => {
                // Unlike other properties with expressions that evaluate to
                // null, the default value for `*-pattern` properties is an
                // empty string and will not have a valid entry in the
                // pattern positions. We still need to populate the attribute
                // buffers to avoid crashes when we try to draw the layer
                // because we don't know at draw time if all features were
                // evaluated to valid pattern dependencies.
                buffer.fill(*populated_count..length, *vertex_offset, &pattern_vertex([0; 4], 1.0));
                *populated_count = (*populated_count).max(length);
            }
        }
    }

    /// The zoom interpolation factors, always (0, 0) for pattern binders.
    #[must_use]
    #[expect(clippy::unused_self, reason = "the call of every binder, which the others' factors read")]
    pub fn interpolation_factor(&self, _current_zoom: f32) -> (f32, f32) {
        (0.0, 0.0)
    }

    /// Where the property's attribute `index` reads the pattern values in
    /// `shared`, the vertices of `buffer`: the from (0) and to (1)
    /// attributes read the same place in the atlas, and the third its pixel
    /// ratio. `None` without values.
    pub(crate) fn apply_paint_property(&self, index: usize) -> Option<(AttributeDataType, u32)> {
        let vertex_offset = self.kind.vertex_offset()?;
        Some(match index {
            0 | 1 => (AttributeDataType::UShort4, vertex_offset as u32),
            _ => (AttributeDataType::Float, (vertex_offset + PATTERN_PIXEL_RATIO_OFFSET) as u32),
        })
    }
}

/// What a layer's set of binders and [`bind_paint_property`] do
/// with either binder enum.
pub trait PaintPropertyBinderBase {
    /// Places the binder's values in `buffer`'s interleaved vertex.
    fn set_interleaved(&mut self, buffer: &mut InterleavedVertexBuffer);
    #[expect(
        clippy::too_many_arguments,
        reason = "the vertex buffer, the feature and its index range, its patterns, the tile and the formatted section that evaluate a property"
    )]
    /// Writes the values of `feature`, the feature at `index`, into `buffer`
    /// for the vertices up to `length`.
    fn populate(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        pattern_positions: &ImagePositions,
        pattern_dependencies: Option<&PatternDependency>,
        canonical: &CanonicalTileID,
        world: &WorldMapping,
        formatted_section: &Value,
    );
    /// Rewrites the vertex data that depends on feature state. The default,
    /// for the constant and cross-faded binders, does nothing.
    fn update_vectors(
        &mut self,
        _buffer: &mut InterleavedVertexBuffer,
        _states: &crate::layer::bucket::FeatureStates,
        _layer: &TileLayer<'_>,
    ) {
    }
    /// True if a feature state change rewrites this binder's vertex data.
    fn depends_on_feature_state(&self) -> bool {
        false
    }
    /// The number of vertices whose values `buffer` holds for the binder.
    fn binder_vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize;
    /// How the binder's attribute `index`, in the order of the attribute
    /// names `paint_property_binders!` gives it, reads its values in a vertex
    /// of `buffer`: its format and offset; `None` for a constant.
    fn attribute(&self, buffer: &InterleavedVertexBuffer, index: usize) -> Option<(AttributeDataType, u32)>;
}

impl<T: BinderValue> PaintPropertyBinderBase for PaintPropertyBinder<T> {
    fn set_interleaved(&mut self, buffer: &mut InterleavedVertexBuffer) {
        self.set_interleaved_buffer(buffer);
    }
    /// Writes the values of `feature`, the feature at `index`, into `buffer`
    /// for the vertices up to `length`.
    fn populate(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        _pattern_positions: &ImagePositions,
        _pattern_dependencies: Option<&PatternDependency>,
        canonical: &CanonicalTileID,
        world: &WorldMapping,
        formatted_section: &Value,
    ) {
        let inputs = binder_eval_context(canonical, world, formatted_section);
        self.populate_vertex_vector(buffer, feature, length, index, &inputs);
    }
    fn update_vectors(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        states: &crate::layer::bucket::FeatureStates,
        layer: &TileLayer<'_>,
    ) {
        self.update_vertex_vectors(buffer, states, layer);
    }
    fn depends_on_feature_state(&self) -> bool {
        match &self.kind {
            PaintPropertyBinderKind::Constant { .. } => false,
            PaintPropertyBinderKind::Function { function, .. } => function.depends_on_feature_state(),
        }
    }
    fn binder_vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize {
        self.vertex_count(buffer)
    }
    fn attribute(&self, buffer: &InterleavedVertexBuffer, _index: usize) -> Option<(AttributeDataType, u32)> {
        self.apply_paint_property(buffer)
    }
}

impl PaintPropertyBinderBase for CrossFadedPaintPropertyBinder<Image> {
    fn set_interleaved(&mut self, buffer: &mut InterleavedVertexBuffer) {
        self.set_interleaved_buffer(buffer);
    }
    /// Writes the values of `feature`, the feature at `index`, into `buffer`
    /// for the vertices up to `length`.
    fn populate(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        _feature: &dyn GeometryTileFeature,
        length: usize,
        _index: usize,
        pattern_positions: &ImagePositions,
        pattern_dependencies: Option<&PatternDependency>,
        _canonical: &CanonicalTileID,
        _world: &WorldMapping,
        _formatted_section: &Value,
    ) {
        self.populate_vertex_vector(buffer, length, pattern_positions, pattern_dependencies);
    }
    fn binder_vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize {
        self.vertex_count(buffer)
    }
    fn attribute(&self, _buffer: &InterleavedVertexBuffer, index: usize) -> Option<(AttributeDataType, u32)> {
        self.apply_paint_property(index)
    }
}

/// How a program reads a layer's data-driven paint values ([`PaintBinders`]):
/// the vertices of the values it reads as attributes, and the properties it
/// reads from uniforms instead, which pick its variant
/// ([`Resources::shader_key`](crate::draw::Resources::shader_key)).
#[derive(Clone, Debug, Default)]
pub struct PaintAttributes {
    /// The values' vertices, which a mesh reads beside its own
    /// ([`MeshDesc::vertices`](crate::draw::MeshDesc::vertices), or
    /// `instances` for a draw of instances); `None` where it reads none.
    pub vertices: Option<VertexBinding>,
    pub uniforms: Uniforms,
}

/// Adds `binder`'s values in `buffer`, the interleaved vertex of the paint
/// values, as the attributes `attributes` to `read`, or records the
/// properties of those names in `uniforms` where the property is constant
/// or has no values.
pub fn bind_paint_property(
    binder: &dyn PaintPropertyBinderBase,
    buffer: &InterleavedVertexBuffer,
    attributes: &[&'static str],
    is_constant: bool,
    read: &mut Vec<VertexAttribute>,
    uniforms: &mut Uniforms,
) {
    if is_constant || binder.binder_vertex_count(buffer) == 0 {
        for &attribute in attributes {
            uniforms.insert(attribute);
        }
    } else {
        for (index, &name) in attributes.iter().enumerate() {
            if let Some((format, offset)) = binder.attribute(buffer, index) {
                read.push(VertexAttribute { name, format, offset });
            }
        }
    }
}

/// The attributes `read` of `vertices`, the vertices of `buffer`, and
/// `uniforms`: what a layer's set of binders binds.
#[must_use]
pub fn paint_attributes(
    buffer: &InterleavedVertexBuffer,
    vertices: Option<&VertexBuffer>,
    read: Vec<VertexAttribute>,
    uniforms: Uniforms,
) -> PaintAttributes {
    let vertices = vertices.filter(|_| !read.is_empty()).map(|vertices| {
        debug_assert_eq!(vertices.count() / buffer.stride.max(1), buffer.vertex_count);
        VertexBinding::new(vertices, buffer.stride as u32, read)
    });
    PaintAttributes { vertices, uniforms }
}

/// A layer type's binders of its data-driven paint properties, one per
/// property, sharing one [`InterleavedVertexBuffer`]: what
/// `paint_property_binders!` declares.
pub trait PaintBinders: Clone + Send + mln_wire::Wire + 'static {
    /// The evaluated paint values whose data-driven properties the binders
    /// write.
    type Paint: 'static;

    /// The binders of `paint` in a tile at `zoom`.
    fn new(paint: &Self::Paint, zoom: f32) -> Self;

    /// The values, one interleaved vertex per vertex of the bucket.
    fn vertices_mut(&mut self) -> &mut InterleavedVertexBuffer;

    /// Writes the values of `feature`, the feature at `index` of the tile
    /// `canonical` of the world square of `world`, in its text's formatted
    /// section `section`, with the images of its patterns `pattern` among
    /// `positions`, into the vertices up to `length`.
    #[expect(clippy::too_many_arguments, reason = "the feature, its vertices, its tile, its section and its patterns")]
    fn populate(
        &mut self,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        positions: &ImagePositions,
        pattern: Option<&PatternDependency>,
        canonical: &CanonicalTileID,
        world: &WorldMapping,
        section: &Value,
    );

    /// Rewrites the values that read feature state for `states`, the states
    /// of the features of `layer`.
    fn feature_state(&mut self, states: &crate::layer::bucket::FeatureStates, layer: &TileLayer<'_>);

    /// Whether a feature state change rewrites the values.
    fn depends_on_feature_state(&self) -> bool;
}

/// A set of binders `P` for each layer of a layout's group, which their
/// bucket holds.
#[derive(Clone, Debug, mln_wire::Wire)]
#[wire(bound = "P: mln_wire::Wire")]
pub struct LayerBinders<P> {
    /// Each layer's id and binders, in the group's order.
    layers: Vec<(String, P)>,
}

impl<P> Default for LayerBinders<P> {
    /// The binders of no layer.
    fn default() -> Self {
        LayerBinders { layers: Vec::new() }
    }
}

impl<P> LayerBinders<P> {
    /// Creates binders from a pre-built list of `(layer_id, binders)` entries.
    #[must_use]
    pub fn from_layers(layers: Vec<(String, P)>) -> Self {
        LayerBinders { layers }
    }

    /// The binders of the layer `id`, if it is one of the group's.
    #[must_use]
    pub fn get(&self, id: &str) -> Option<&P> {
        self.layers.iter().find(|(layer, _)| layer == id).map(|(_, binders)| binders)
    }

    /// Each layer's binders.
    pub fn values(&self) -> impl Iterator<Item = &P> {
        self.layers.iter().map(|(_, binders)| binders)
    }

    /// Each layer's binders, to change.
    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut P> {
        self.layers.iter_mut().map(|(_, binders)| binders)
    }

    /// Each layer's id and binders, to change.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (&str, &mut P)> {
        self.layers.iter_mut().map(|(id, binders)| (id.as_str(), binders))
    }
}

impl<P: PaintBinders> LayerBinders<P> {
    /// The binders of each of `layers`, the first of each id, of their
    /// paint values at `zoom`.
    pub fn new<T>(layers: &[Arc<crate::layer::layer_type::EvaluatedLayer<T>>], zoom: f32) -> Self
    where
        T: mln_style::layer::StyleLayerType<PaintProperties: mln_style::layer::PaintSet<PossiblyEvaluated = P::Paint>>,
    {
        let mut binders: Vec<(String, P)> = Vec::with_capacity(layers.len());
        for layer in layers {
            if !binders.iter().any(|(id, _)| *id == layer.style.id) {
                binders.push((layer.style.id.clone(), P::new(&layer.paint, zoom)));
            }
        }
        LayerBinders { layers: binders }
    }

    /// Writes `feature`'s values into each layer's binders, with each
    /// layer's of `patterns` among `positions`, as [`PaintBinders::populate`]
    /// does.
    #[expect(clippy::too_many_arguments, reason = "the feature, its vertices, its tile, its section and its patterns")]
    pub fn populate(
        &mut self,
        feature: &dyn GeometryTileFeature,
        length: usize,
        index: usize,
        positions: &ImagePositions,
        patterns: Option<&PatternLayerMap>,
        canonical: &CanonicalTileID,
        world: &WorldMapping,
        section: &Value,
    ) {
        for (id, binders) in &mut self.layers {
            let pattern = patterns.and_then(|patterns| patterns.get(id));
            binders.populate(feature, length, index, positions, pattern, canonical, world, section);
        }
    }
}

/// Declares the binders of one layer type's data-driven paint properties: a
/// struct with one binder per property, each with the names of the attributes
/// a program reads its values from (fields in the interleaved vertex order),
/// and the shared `InterleavedVertexBuffer`, and its [`PaintBinders`].
#[macro_export]
macro_rules! paint_property_binders {
    (
        $(#[$meta:meta])*
        pub struct $name:ident for $props:path {
            $($field:ident: $binder:ty => [$($attribute:expr),+]),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Clone, Debug, Default, $crate::__private::mln_wire::Wire)]
        #[wire(crate = $crate::__private::mln_wire, default)]
        pub(crate) struct $name {
            pub interleaved_vertex_buffer: $crate::layer::binders::InterleavedVertexBuffer,
            $(pub $field: $binder,)+
        }

        impl $crate::layer::binders::PaintBinders for $name {
            type Paint = $props;

            fn new(properties: &$props, z: f32) -> Self {
                let mut result = $name {
                    interleaved_vertex_buffer: Default::default(),
                    $($field: <$binder>::create(&properties.$field, z),)+
                };
                $($crate::layer::binders::PaintPropertyBinderBase::set_interleaved(
                    &mut result.$field, &mut result.interleaved_vertex_buffer);)+
                result
            }

            fn vertices_mut(&mut self) -> &mut $crate::layer::binders::InterleavedVertexBuffer {
                &mut self.interleaved_vertex_buffer
            }

            fn populate(
                &mut self,
                feature: &dyn $crate::__private::mln_style::feature::GeometryTileFeature,
                length: usize,
                index: usize,
                pattern_positions: &$crate::text::atlas::ImagePositions,
                pattern_dependencies: Option<&$crate::layer::binders::PatternDependency>,
                canonical: &$crate::__private::mln_style::tile_id::CanonicalTileID,
                world: &$crate::__private::mln_style::crs::WorldMapping,
                formatted_section: &$crate::__private::mln_style::expression::Value,
            ) {
                self.interleaved_vertex_buffer.begin_populate(length);

                $($crate::layer::binders::PaintPropertyBinderBase::populate(
                    &mut self.$field,
                    &mut self.interleaved_vertex_buffer,
                    feature,
                    length,
                    index,
                    pattern_positions,
                    pattern_dependencies,
                    canonical,
                    world,
                    formatted_section,
                );)+

                self.interleaved_vertex_buffer.end_populate(length);
                // The render thread copies the vector when it builds draws.
            }

            fn feature_state(
                &mut self,
                states: &$crate::layer::bucket::FeatureStates,
                layer: &$crate::tile::TileLayer<'_>,
            ) {
                // Values that moved to the render thread don't depend on
                // feature state (`depends_on_feature_state`).
                if self.interleaved_vertex_buffer.shared_vertex_vector.is_moved() {
                    return;
                }
                $($crate::layer::binders::PaintPropertyBinderBase::update_vectors(
                    &mut self.$field, &mut self.interleaved_vertex_buffer, states, layer);)+
            }

            fn depends_on_feature_state(&self) -> bool {
                false $(|| $crate::layer::binders::PaintPropertyBinderBase::depends_on_feature_state(
                    &self.$field))+
            }
        }

        impl $name {
            /// How a program reads the values of `evaluated`'s data-driven
            /// properties in `vertices`, the vertices of the paint values,
            /// and which of the properties it reads from uniforms.
            pub(crate) fn paint(
                &self,
                evaluated: &$props,
                vertices: Option<&$crate::draw::VertexBuffer>,
            ) -> $crate::layer::binders::PaintAttributes {
                let mut read = Vec::new();
                let mut uniforms = $crate::draw::Uniforms::default();
                $($crate::layer::binders::bind_paint_property(
                    &self.$field,
                    &self.interleaved_vertex_buffer,
                    &[$($attribute),+],
                    evaluated.$field.is_constant(),
                    &mut read,
                    &mut uniforms,
                );)+
                $crate::layer::binders::paint_attributes(&self.interleaved_vertex_buffer, vertices, read, uniforms)
            }
        }
    };
}

/// The images of a feature's pattern at the zooms its cross-fade reads: a
/// pattern property's dependency, which its binder takes the positions of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PatternDependency {
    pub min: String,
    pub mid: String,
    pub max: String,
}

/// Each layer's [`PatternDependency`] of a feature, by layer id.
pub type PatternLayerMap = HashMap<String, PatternDependency>;
