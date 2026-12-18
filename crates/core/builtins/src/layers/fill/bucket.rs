use mln_engine::layer::binders::{CrossFadedPaintPropertyBinder, LayerBinders, PaintPropertyBinder};
use mln_engine::layer::{Bucket, GeometryVec, Upload};
use mln_style::color::Color;
use mln_style::expression::Image;
use mln_style::feature::{GeometryCollection, GeometryCoordinate};
use mln_style::hash::{HashMap, HashSet};
use mln_style::layers::fill_layer_properties::FillPaintProperties;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::tile_id::CanonicalTileID;
use mln_wire::sorted;

use crate::layers::fill::corners::FillArcVertex;
use crate::layers::fill::layer::draws_outline_quads;
use crate::layers::fill::mesh::{ArcBuffers, FillBuffers};
use crate::layers::segments::{Indexed, SegmentBase};
use crate::layers::tessellator::Tessellator;
use crate::log_target;

mln_engine::paint_property_binders!(
    [rows]
    pub struct FillBinders for FillPaintProperties<PossiblyEvaluated> {
        // Keep colors in a single texel and the atlas rectangle texel-aligned.
        fill_color: PaintPropertyBinder<Color> => ["color"],
        fill_outline_color: PaintPropertyBinder<Color> => ["outline_color"],
        fill_pattern: CrossFadedPaintPropertyBinder<Image> => ["pattern_from", "pattern_to", "pattern_pixel_ratio"],
        fill_opacity: PaintPropertyBinder<f32> => ["opacity"],
    }
);

impl FillBinders {
    pub(crate) fn row_layout(&self) -> u32 {
        crate::layers::rows::layout(
            &self.interleaved_vertex_buffer,
            self.source_rows(),
            &[
                (&self.fill_color, 0),
                (&self.fill_outline_color, 0),
                (&self.fill_opacity, 0),
                (&self.fill_pattern, 0),
                (&self.fill_pattern, 2),
            ],
        )
    }
}

/// The position and feature index share a buffer so pulled outlines fit
/// both endpoints and the paint rows in three storage bindings.
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct FillRowVertex {
    pub(crate) pos: [i16; 2],
    pub(crate) feature: u32,
}

mln_engine::vertex_attributes!(FillRowVertex { pos => "pos": Short2, feature => "feature": UInt });

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct FillLayoutVertex {
    pub(crate) a1: [i16; 2],
}

mln_engine::vertex_attributes!(FillLayoutVertex { a1 => "pos": Short2 });

impl FillLayoutVertex {
    pub(crate) fn new(p: GeometryCoordinate) -> Self {
        FillLayoutVertex { a1: [p.x, p.y] }
    }
}

#[derive(Clone, mln_wire::Wire)]
pub(crate) struct FillBucket {
    pub(crate) basic_lines: GeometryVec<u16>,
    pub(crate) basic_line_segments: Vec<SegmentBase>,

    pub(crate) vertices: GeometryVec<FillLayoutVertex>,
    pub(crate) row_vertices: GeometryVec<FillRowVertex>,
    /// Exclusive end of each feature's vertices, used only during layout.
    #[wire(skip)]
    row_ends: Option<Vec<usize>>,
    /// Where the outline segment that starts at each vertex ends, the
    /// vertex itself where none does: an instanced outline draws a segment
    /// per vertex. A device that draws the outlines as lines discards them.
    pub(crate) outline_ends: GeometryVec<FillLayoutVertex>,
    pub(crate) triangles: GeometryVec<u16>,
    pub(crate) triangle_segments: Vec<SegmentBase>,
    pub(crate) subdivision_granularity: SubdivisionGranularitySetting,
    /// Whether the layers round the polygons' corners: then `arcs` and
    /// `outline_end_arcs` say how each of `vertices` and `outline_ends`
    /// moves with the corner distance, and are empty otherwise.
    pub(crate) rounds_corners: bool,
    /// The tile units in a meter on the ground at the tile's center
    /// ([`tile_units_per_ground_meter`](crate::layers::fill_extrusion::bucket::tile_units_per_ground_meter)),
    /// the scale that the corner distance takes across the tile: 0 where the
    /// layers don't round corners.
    pub(crate) units_per_meter: f64,
    pub(crate) arcs: GeometryVec<FillArcVertex>,
    pub(crate) outline_end_arcs: GeometryVec<FillArcVertex>,

    pub(crate) paint_property_binders: LayerBinders<FillBinders>,

    #[wire(with = "sorted::map")]
    sdf_patterns: HashMap<String, bool>,
    #[wire(with = "sorted::set")]
    mixed_sdf_pattern_layers: HashSet<String>,
}

impl FillBucket {
    /// A bucket with no features of the layers of `paint_property_binders`,
    /// which splits its polygons as `subdivision_granularity` says, and
    /// rounds their corners if `rounds_corners`, in a tile with
    /// `units_per_meter` tile units in a meter on the ground.
    #[must_use]
    pub(crate) fn new(
        paint_property_binders: LayerBinders<FillBinders>,
        subdivision_granularity: SubdivisionGranularitySetting,
        rounds_corners: bool,
        units_per_meter: f64,
    ) -> Self {
        let has_rows = paint_property_binders.values().any(|b| b.interleaved_vertex_buffer.stride != 0);
        FillBucket {
            basic_lines: GeometryVec::default(),
            basic_line_segments: Vec::new(),
            vertices: GeometryVec::default(),
            row_vertices: GeometryVec::default(),
            row_ends: has_rows.then(Vec::new),
            outline_ends: GeometryVec::default(),
            triangles: GeometryVec::default(),
            triangle_segments: Vec::new(),
            subdivision_granularity,
            rounds_corners,
            units_per_meter,
            arcs: GeometryVec::default(),
            outline_end_arcs: GeometryVec::default(),
            paint_property_binders,
            sdf_patterns: HashMap::default(),
            mixed_sdf_pattern_layers: HashSet::default(),
        }
    }

    /// Adds the polygons of `geometry`, a feature's in the tile `canonical`.
    pub(crate) fn add_geometry(
        &mut self,
        geometry: &GeometryCollection,
        canonical: &CanonicalTileID,
        tessellator: &mut Tessellator,
    ) -> Option<usize> {
        let mut buffers = FillBuffers {
            vertices: self.vertices.get_mut(),
            outline_ends: self.outline_ends.get_mut(),
            triangles: Indexed { indexes: self.triangles.get_mut(), segments: &mut self.triangle_segments },
            lines: Indexed { indexes: self.basic_lines.get_mut(), segments: &mut self.basic_line_segments },
            arcs: self
                .rounds_corners
                .then(|| ArcBuffers { vertices: self.arcs.get_mut(), outline_ends: self.outline_end_arcs.get_mut() }),
        };
        let granularity = self.subdivision_granularity.fill.granularity_for_zoom_level(canonical.z);
        buffers.add_polygons(geometry, canonical, granularity, tessellator);
        let ends = self.row_ends.as_mut()?;
        let end = self.vertices.len();
        if end == ends.last().copied().unwrap_or_default() {
            return None;
        }
        ends.push(end);
        Some(ends.len())
    }

    /// Interleave indices on the worker after tessellation. Only one of
    /// the two position streams crosses to the render thread.
    pub(crate) fn finish(&mut self) {
        let Some(ends) = self.row_ends.take() else { return };
        let positions = std::mem::take(&mut self.vertices);
        let positions = positions.data();
        let mut first = 0;
        let rows = self.row_vertices.get_mut();
        rows.reserve(positions.len());
        for (feature, end) in ends.into_iter().enumerate() {
            rows.extend(positions[first..end].iter().map(|v| FillRowVertex { pos: v.a1, feature: feature as u32 }));
            first = end;
        }
    }

    /// Whether the bucket has anything to draw.
    #[must_use]
    pub(crate) fn has_data(&self) -> bool {
        !self.triangle_segments.is_empty() || !self.basic_line_segments.is_empty()
    }

    /// Records whether the layer `layer_id` draws a pattern that is an SDF
    /// image; a layer can't mix both.
    pub(crate) fn record_sdf_pattern(&mut self, layer_id: &str, sdf: bool) {
        match self.sdf_patterns.get(layer_id) {
            None => {
                self.sdf_patterns.insert(layer_id.to_owned(), sdf);
            }
            Some(&existing) => {
                if existing != sdf && self.mixed_sdf_pattern_layers.insert(layer_id.to_owned()) {
                    tracing::warn!(
                        target: log_target::STYLE,
                        layer_id = %layer_id,
                        "Cannot mix SDF and non-SDF fill patterns in a layer"
                    );
                }
            }
        }
    }

    /// Whether the layer `layer_id`'s patterns are SDF images.
    #[must_use]
    pub(crate) fn is_sdf_pattern(&self, layer_id: &str) -> bool {
        self.sdf_patterns.get(layer_id).copied().unwrap_or(false)
    }
}

impl Bucket for FillBucket {
    fn upload(&mut self, up: &mut Upload<'_>) {
        if self.row_vertices.is_empty() {
            up.vec(&mut self.vertices);
        } else {
            up.vec(&mut self.row_vertices);
        }
        up.indexes(&mut self.triangles);
        if self.rounds_corners {
            up.vec(&mut self.arcs);
        }
        if let Some(caps) = up.caps() {
            if draws_outline_quads(caps) {
                self.basic_lines.discard();
                up.vec(&mut self.outline_ends);
                if self.rounds_corners {
                    up.vec(&mut self.outline_end_arcs);
                }
            } else {
                up.indexes(&mut self.basic_lines);
                self.outline_ends.discard();
                self.outline_end_arcs.discard();
            }
        }
        up.rows(&mut self.paint_property_binders);
    }
}

#[cfg(test)]
#[path = "bucket_test.rs"]
mod tests;
