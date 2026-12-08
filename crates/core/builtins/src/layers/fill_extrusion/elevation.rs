//! The colors of a `fill-extrusion-color` that reads `["elevation"]`, the
//! height above the ground: each extrusion's colors at heights a step apart,
//! from the ground to its top, which its fragments read at their own height
//! from a texture of the bucket's.
//!
//! An extrusion's colors are a run of the texture's texels, as many pairs as
//! it has steps: its colors at the two zooms its tile's values interpolate
//! between, side by side. The texture's rows follow on from each other, so a
//! run may continue from the end of one row to the start of the next.
//! Extrusions whose colors read the same values of their features share a
//! run, so a color that reads no feature property has a single run.

use std::ops::Range;
use std::rc::Rc;

use mln_engine::draw::{Resources, Texture};
use mln_engine::layer::binders::{
    InterleavedVertexBuffer, InterleavedVertexData, PaintPropertyBinder, PaintPropertyBinderBase, PatternDependency,
};
use mln_engine::layer::{BuildCx, EvaluatedLayer};
use mln_engine::text::atlas::ImagePositions;
use mln_engine::tile::TileLayer;
use mln_gfx::AttributeDataType;
use mln_gfx::types::TextureFilterType;
use mln_style::bitmap::PremultipliedImage;
use mln_style::color::Color;
use mln_style::crs::WorldMapping;
use mln_style::expression::{Dependency, EvaluationContext, Value, feature_property_keys};
use mln_style::feature::{GeometryTileFeature, Value as FeatureValue};
use mln_style::layers::FillExtrusion;
use mln_style::property::evaluated::Evaluated;
use mln_style::property::expression::PropertyExpression;
use mln_style::property::value::PropertyValue;
use mln_style::range::Range as ZoomRange;
use mln_style::size::Size;
use mln_style::tile_id::CanonicalTileID;

/// The define of the programs' variants that color extrusions by elevation.
pub(crate) const ELEVATION_COLOR_DEFINE: &str = "ELEVATION_COLOR";

/// The steps a meter of an extrusion's colors has. The shaders read them at
/// this many a meter.
const STEPS_PER_METER: f32 = 4.0;

/// The texels of a row of the texture.
const ROW_TEXELS: usize = 1024;

/// The most texels of the texture, in rows that every GPU can make. A run
/// that would go past them ends where they do, so that the extrusion's
/// upper colors are those at the run's top.
const MAX_TEXELS: usize = ROW_TEXELS * 2048;

/// The alpha of a texel whose color blends into the next step's. Extrusions
/// ignore their colors' alpha, so the alpha of any other texel says where in
/// the step its color gives way to the next step's without blending, in
/// 254ths of the step: where a `step` expression changes color.
const BLENDS: u8 = 255;

/// A run of texels: where it starts, and how many steps it has.
#[derive(Clone, Copy, Debug, PartialEq, Eq, mln_wire::Wire)]
struct Run {
    start: u32,
    steps: u32,
}

/// The colors of a `fill-extrusion-color` that reads `["elevation"]`, of the
/// extrusions of a bucket.
#[derive(Debug, mln_wire::Wire)]
pub(crate) struct ElevationColors {
    expression: PropertyExpression<Color>,
    default: Color,
    /// The tile's zoom.
    zoom: f32,
    /// The zooms that the colors interpolate between, the same twice for a
    /// color that doesn't read the zoom.
    zooms: ZoomRange<f32>,
    vertex_data: InterleavedVertexData,
    /// The texels of the runs, premultiplied RGB and the alpha of [`BLENDS`],
    /// in their order.
    texels: Vec<u8>,
    /// The feature properties the color reads, if they are all it reads of
    /// a feature ([`feature_property_keys`]): features with the same values
    /// of them share a run.
    #[wire(skip)]
    keys: Option<Vec<String>>,
    /// The run of each of those values, by the values.
    #[wire(skip)]
    shared: Vec<(Vec<Option<FeatureValue>>, Run)>,
}

impl Clone for ElevationColors {
    fn clone(&self) -> Self {
        // `keys` and `shared` are layout-only deduplication state, matching `#[wire(skip)]`.
        ElevationColors {
            expression: self.expression.clone(),
            default: self.default,
            zoom: self.zoom,
            zooms: self.zooms,
            vertex_data: self.vertex_data.clone(),
            texels: self.texels.clone(),
            keys: None,
            shared: Vec::new(),
        }
    }
}

impl ElevationColors {
    /// The colors of `expression`, of a tile at `zoom`, with `default`
    /// where it gives none.
    fn new(expression: PropertyExpression<Color>, default: Color, zoom: f32) -> ElevationColors {
        let zooms =
            if expression.is_zoom_constant() { ZoomRange::new(zoom, zoom) } else { ZoomRange::new(zoom, zoom + 1.0) };
        let keys = feature_property_keys(expression.expression());
        ElevationColors {
            keys,
            expression,
            default,
            zoom,
            zooms,
            vertex_data: InterleavedVertexData::Uninitialized,
            texels: Vec::new(),
            shared: Vec::new(),
        }
    }

    fn eval_color(
        &self,
        feature: &dyn GeometryTileFeature,
        inputs: &EvaluationContext<'_>,
        zoom: f32,
        step: u32,
        fraction: f32,
    ) -> [f32; 3] {
        let context = EvaluationContext {
            zoom: Some(f64::from(zoom)),
            feature: Some(feature),
            elevation: Some((step as f32 + fraction) / STEPS_PER_METER),
            ..*inputs
        };
        let [r, g, b, _] = self.expression.evaluate(&context, self.default).to_premultiplied();
        [r, g, b]
    }

    /// Computes one step texel (premultiplied RGB + step-change alpha).
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn step_texel(
        &self,
        feature: &dyn GeometryTileFeature,
        inputs: &EvaluationContext<'_>,
        zoom: f32,
        step: u32,
    ) -> [u8; 4] {
        let distance = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs());
        let here = self.eval_color(feature, inputs, zoom, step, 0.0);
        let next = self.eval_color(feature, inputs, zoom, step, 1.0);
        let span = distance(here, next);
        let alpha = if span < 1.0 / 255.0 {
            BLENDS
        } else {
            let blend =
                [f32::midpoint(here[0], next[0]), f32::midpoint(here[1], next[1]), f32::midpoint(here[2], next[2])];
            if distance(self.eval_color(feature, inputs, zoom, step, 0.5), blend) < span / 4.0 {
                BLENDS
            } else {
                // Where the color changes: past `below`, up to `above`.
                let (mut below, mut above) = (0.0f32, 1.0f32);
                for _ in 0..8 {
                    let fraction = f32::midpoint(below, above);
                    let color = self.eval_color(feature, inputs, zoom, step, fraction);
                    if distance(color, here) <= distance(color, next) {
                        below = fraction;
                    } else {
                        above = fraction;
                    }
                }
                // Down to a 254th, so that the color at the change is `next`'s, and at
                // least one, since the color at the step is `here`.
                (below * 254.0).floor().clamp(1.0, 254.0) as u8
            }
        };
        [(here[0] * 255.0).round() as u8, (here[1] * 255.0).round() as u8, (here[2] * 255.0).round() as u8, alpha]
    }

    /// The texels of the steps `steps` of a run of `feature`'s colors, with
    /// `inputs`.
    fn run_texels(
        &self,
        feature: &dyn GeometryTileFeature,
        steps: Range<u32>,
        inputs: &EvaluationContext<'_>,
    ) -> Vec<u8> {
        let zoom_constant = self.zooms.min == self.zooms.max;
        let mut texels = Vec::with_capacity(8 * steps.len());
        for step in steps {
            let min = self.step_texel(feature, inputs, self.zooms.min, step);
            let max = if zoom_constant { min } else { self.step_texel(feature, inputs, self.zooms.max, step) };
            texels.extend_from_slice(&min);
            texels.extend_from_slice(&max);
        }
        texels
    }

    /// `steps` more steps, or as many as the texture has room for.
    fn room(&self, steps: u32) -> u32 {
        let free = MAX_TEXELS.saturating_sub(self.texels.len() / 4) / 2;
        steps.min(free as u32)
    }

    /// Adds the colors of `feature`, whose extrusion is `top` meters high,
    /// for its vertices `vertices` of `buffer`, with `inputs`.
    fn add_feature(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        vertices: Range<usize>,
        feature: &dyn GeometryTileFeature,
        top: f32,
        inputs: &EvaluationContext<'_>,
    ) {
        let Some(offset) = self.vertex_data.offset() else { return };
        // A step past the top, which the top blends toward.
        let most = (MAX_TEXELS / 2) as f32 / STEPS_PER_METER;
        let steps = (top.clamp(0.0, most) * STEPS_PER_METER) as u32 + 2;
        let key = self.keys.as_ref().map(|keys| {
            let mut values = Vec::with_capacity(keys.len());
            for key in keys {
                values.push(feature.value(key));
            }
            values
        });
        let shared_pos = key.as_ref().and_then(|key| self.shared.iter().position(|(k, _)| k == key));
        let shared = shared_pos.map(|pos| self.shared[pos].1);
        let run = match shared {
            Some(run) if run.steps >= steps => run,
            // The last run grows in place.
            Some(run) if run.start as usize + 2 * run.steps as usize == self.texels.len() / 4 => {
                let steps = run.steps + self.room(steps - run.steps);
                let more = self.run_texels(feature, run.steps..steps, inputs);
                self.texels.extend_from_slice(&more);
                Run { start: run.start, steps }
            }
            // Another shared run takes twice the steps of the one it
            // replaces, so that taller extrusions seldom need another.
            _ => {
                let steps = self.room(shared.map_or(steps, |run| steps.max(2 * run.steps)));
                let start = (self.texels.len() / 4) as u32;
                let texels = self.run_texels(feature, 0..steps, inputs);
                self.texels.extend_from_slice(&texels);
                // Past the texture's texels, the first run's colors.
                if steps == 0 { Run { start: 0, steps: 1 } } else { Run { start, steps } }
            }
        };
        if let Some(pos) = shared_pos {
            self.shared[pos].1 = run;
        } else if let Some(key) = key {
            self.shared.push((key, run));
        }
        let value = [run.start as f32, run.steps as f32];
        buffer.fill(vertices, offset, bytemuck::cast_slice(&value));
    }

    /// The texture of the runs, for draws of the variants that color by
    /// elevation ([`ELEVATION_COLOR_DEFINE`]).
    pub(crate) fn texture(&self, res: &mut Resources<'_>) -> Texture {
        let texels = (self.texels.len() / 4).max(1);
        let width = texels.min(ROW_TEXELS);
        let height = texels.div_ceil(ROW_TEXELS);
        let mut data = self.texels.clone();
        data.resize(4 * width * height, 0);
        let image = PremultipliedImage::from_vec(Size::new(width as u32, height as u32), data);
        res.image_texture(Rc::new(image), crate::layers::clamp_sampler(TextureFilterType::Nearest))
    }
}

/// The highest that an extrusion of `feature` in `layer` stands in a tile at
/// `zoom`, which draws from it up to the next zoom, in meters, with the
/// tile's `inputs`: of its value as laid out, and of the value
/// it has at any zoom in between, which a height that reads only the zoom
/// has at the frame's. That value is highest at either zoom or at a stop of
/// its zoom curve between them.
fn top(
    layer: &EvaluatedLayer<FillExtrusion>,
    feature: &dyn GeometryTileFeature,
    zoom: f32,
    inputs: &EvaluationContext<'_>,
) -> f32 {
    let context = |zoom: f32| EvaluationContext { zoom: Some(f64::from(zoom)), feature: Some(feature), ..*inputs };
    let laid_out = |zoom: f32| layer.paint.fill_extrusion_height.evaluate(&context(zoom));
    let ends = laid_out(zoom).max(laid_out(zoom + 1.0));
    match &layer.style.paint.fill_extrusion_height.value {
        PropertyValue::Undefined => ends,
        PropertyValue::Constant(height) => ends.max(*height),
        PropertyValue::Expression(expression) => {
            let mut best =
                ends.max(expression.evaluate(&context(zoom), 0.0)).max(expression.evaluate(&context(zoom + 1.0), 0.0));
            for stop in expression.zoom_stops() {
                let stop = stop as f32;
                if stop >= zoom && stop < zoom + 1.0 {
                    best = best.max(expression.evaluate(&context(stop), 0.0));
                }
            }
            best
        }
    }
}

/// The binder of `fill-extrusion-color`: a plain one, or one of the colors
/// of an expression that reads `["elevation"]`. Feature state doesn't change
/// the colors by elevation, which are of the features as they are laid out.
#[derive(Clone, Debug, mln_wire::Wire)]
pub(crate) enum FillExtrusionColorBinder {
    Plain(PaintPropertyBinder<Color>),
    Elevation(ElevationColors),
}

impl Default for FillExtrusionColorBinder {
    fn default() -> Self {
        FillExtrusionColorBinder::Plain(PaintPropertyBinder::default())
    }
}

impl FillExtrusionColorBinder {
    /// The binder of `value`, of a tile at `zoom`.
    pub(crate) fn create(value: &Evaluated<Color>, zoom: f32) -> Self {
        match value {
            Evaluated::PerFeature { expression, default } if expression.expression().has(Dependency::ELEVATION) => {
                FillExtrusionColorBinder::Elevation(ElevationColors::new(expression.clone(), *default, zoom))
            }
            _ => FillExtrusionColorBinder::Plain(PaintPropertyBinder::create(value, zoom)),
        }
    }

    /// The colors by elevation, if the color reads it.
    pub(crate) fn elevation(&self) -> Option<&ElevationColors> {
        match self {
            FillExtrusionColorBinder::Plain(_) => None,
            FillExtrusionColorBinder::Elevation(colors) => Some(colors),
        }
    }

    /// The factor that interpolates between the colors at the binder's two
    /// zooms.
    pub(crate) fn interpolation_factor(&self, zoom: f32) -> f32 {
        match self {
            FillExtrusionColorBinder::Plain(binder) => binder.interpolation_factor(zoom),
            FillExtrusionColorBinder::Elevation(colors) if colors.zooms.min < colors.zooms.max => {
                let possibly_rounded = if colors.expression.use_integer_zoom() { zoom.floor() } else { zoom };
                let zooms = ZoomRange::new(f64::from(colors.zooms.min), f64::from(colors.zooms.max));
                colors.expression.interpolation_factor(zooms, f64::from(possibly_rounded)).clamp(0.0, 1.0)
            }
            FillExtrusionColorBinder::Elevation(_) => 0.0,
        }
    }
}

impl PaintPropertyBinderBase for FillExtrusionColorBinder {
    fn set_interleaved(&mut self, buffer: &mut InterleavedVertexBuffer) {
        match self {
            FillExtrusionColorBinder::Plain(binder) => binder.set_interleaved(buffer),
            FillExtrusionColorBinder::Elevation(colors) => {
                let offset = buffer.extend_vertex_format(2 * size_of::<f32>(), align_of::<f32>());
                if colors.vertex_data == InterleavedVertexData::Uninitialized {
                    colors.vertex_data = InterleavedVertexData::Interleaved { offset };
                }
            }
        }
    }

    /// Writes a plain binder's values. The colors by elevation are written
    /// once the extrusion's height is known ([`add_elevation_colors`]).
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
    ) {
        if let FillExtrusionColorBinder::Plain(binder) = self {
            binder.populate(
                buffer,
                feature,
                length,
                index,
                pattern_positions,
                pattern_dependencies,
                canonical,
                world,
                formatted_section,
            );
        }
    }

    fn update_vectors(
        &mut self,
        buffer: &mut InterleavedVertexBuffer,
        states: &mln_engine::layer::bucket::FeatureStates,
        layer: &TileLayer<'_>,
    ) {
        if let FillExtrusionColorBinder::Plain(binder) = self {
            binder.update_vectors(buffer, states, layer);
        }
    }

    fn depends_on_feature_state(&self) -> bool {
        match self {
            FillExtrusionColorBinder::Plain(binder) => binder.depends_on_feature_state(),
            FillExtrusionColorBinder::Elevation(_) => false,
        }
    }

    fn binder_vertex_count(&self, buffer: &InterleavedVertexBuffer) -> usize {
        match self {
            FillExtrusionColorBinder::Plain(binder) => binder.binder_vertex_count(buffer),
            FillExtrusionColorBinder::Elevation(colors) => {
                if colors.vertex_data.offset().is_some() {
                    buffer.vertex_count
                } else {
                    0
                }
            }
        }
    }

    /// A plain binder's attribute, or the colors' run of each vertex: where
    /// it starts and its steps.
    fn attribute(&self, buffer: &InterleavedVertexBuffer, index: usize) -> Option<(AttributeDataType, u32)> {
        match self {
            FillExtrusionColorBinder::Plain(binder) => binder.attribute(buffer, index),
            FillExtrusionColorBinder::Elevation(colors) => {
                colors.vertex_data.offset().map(|offset| (AttributeDataType::Float2, offset as u32))
            }
        }
    }
}

/// Adds the colors by elevation of `feature`, whose extrusions are its
/// bucket's vertices `vertices`, for each of the layers of `cx` whose color
/// reads the elevation.
pub(crate) fn add_elevation_colors<'a>(
    binders: impl Iterator<Item = (&'a str, &'a mut super::bucket::FillExtrusionBinders)>,
    cx: &BuildCx<'_, FillExtrusion>,
    feature: &dyn GeometryTileFeature,
    vertices: Range<usize>,
) {
    let layers = cx.layers_by_id();
    let global_state = cx.global_state().map(|state| &**state);
    let inputs = EvaluationContext::default()
        .with_canonical_tile_id(Some(cx.canonical()))
        .with_world(Some(cx.world()))
        .with_global_state(global_state);
    for (id, binders) in binders {
        let FillExtrusionColorBinder::Elevation(colors) = &mut binders.fill_extrusion_color else { continue };
        let Some(layer) = layers.get(id) else { continue };
        let top = top(layer, feature, colors.zoom, &inputs);
        colors.add_feature(&mut binders.interleaved_vertex_buffer, vertices.clone(), feature, top, &inputs);
    }
}
