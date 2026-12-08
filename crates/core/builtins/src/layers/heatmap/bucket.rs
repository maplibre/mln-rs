// As in circle_bucket.rs, the vertices and indices are `GeometryVec`s, which
// a worker fills and the bucket's upload moves into the context's stores,
// which its draws read.

use mln_engine::layer::binders::{LayerBinders, PaintPropertyBinder};
use mln_engine::layer::{Bucket, GeometryVec, Upload};
use mln_style::feature::{GeometryCollection, GeometryCoordinate};
use mln_style::layers::heatmap_layer_properties::HeatmapPaintProperties;
use mln_style::property::stage::PossiblyEvaluated;

use crate::layers::segments::{Indexed, PosVertex, SegmentBase, add_point_quads, upload_point_geometry};

mln_engine::paint_property_binders!(
    pub struct HeatmapBinders for HeatmapPaintProperties<PossiblyEvaluated> {
        heatmap_radius: PaintPropertyBinder<f32> => ["radius"],
        heatmap_weight: PaintPropertyBinder<f32> => ["weight"],
    }
);

/// A heatmap layout vertex, also used for the heatmap texture's quad.
pub(crate) type HeatmapLayoutVertex = PosVertex;
pub(crate) type HeatmapTextureLayoutVertex = HeatmapLayoutVertex;

#[derive(Clone, Default, mln_wire::Wire)]
#[wire(default)]
pub(crate) struct HeatmapBucket {
    pub(crate) vertices: GeometryVec<HeatmapLayoutVertex>,
    /// The center of each vertex's point, which the upload keeps before the
    /// vertices move: where the heights of the ground under them are.
    #[wire(skip)]
    pub(crate) centers: Vec<[i16; 2]>,
    pub(crate) triangles: GeometryVec<u16>,
    pub(crate) segments: Vec<SegmentBase>,
    pub(crate) paint_property_binders: LayerBinders<HeatmapBinders>,
}

impl HeatmapBucket {
    #[must_use]
    pub(crate) fn texture_vertex(p: GeometryCoordinate) -> HeatmapTextureLayoutVertex {
        HeatmapLayoutVertex { a1: [p.x, p.y] }
    }

    /// Adds a quad for each point of `geometry` in the tile; points outside
    /// it are left to the tiles they're in.
    pub(crate) fn add_points(&mut self, geometry: &GeometryCollection) {
        let mut triangles = Indexed { indexes: self.triangles.get_mut(), segments: &mut self.segments };
        add_point_quads(self.vertices.get_mut(), &mut triangles, 0.0, geometry, true);
    }
}

impl Bucket for HeatmapBucket {
    fn upload(&mut self, up: &mut Upload<'_>) {
        upload_point_geometry(&mut self.vertices, &mut self.centers, &mut self.triangles, up);
        up.binders(&mut self.paint_property_binders);
    }
}
