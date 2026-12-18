use mln_engine::MapMode;
use mln_engine::draw::rows::FeatureRowVertex;
use mln_engine::layer::{BuildCx, Layout, LayoutCx};
use mln_style::error::Error;
use mln_style::feature::GeometryTileFeature as _;
use mln_style::geometry::FeatureType;
use mln_style::layers::Heatmap;
use mln_style::types::HeatmapGeometryModeType;

use super::shape::{Shape, ShapeBucket};
use crate::layers::heatmap::bucket::HeatmapBucket;

pub(crate) struct HeatmapLayout {
    /// The indices of the features the filter accepted, in order.
    features: Vec<usize>,
}

impl Layout<Heatmap> for HeatmapLayout {
    type Bucket = HeatmapBucket;

    fn new(cx: &mut LayoutCx<'_, Heatmap>) -> Result<Self, Error> {
        let tile_layer = cx.source_layer()?;
        let context = cx.filter_context();
        let selection = cx.select(&tile_layer, context);
        Ok(HeatmapLayout { features: selection.indexes(&tile_layer)? })
    }

    fn build(self, cx: &mut BuildCx<'_, Heatmap>) -> Result<Option<HeatmapBucket>, Error> {
        let source_layer = cx.source_layer()?;
        let mut bucket = HeatmapBucket { paint_property_binders: cx.binders(), ..HeatmapBucket::default() };

        let mode = cx
            .layers()
            .first()
            .and_then(|layer| layer.style.layout.heatmap_geometry_mode.as_constant())
            .copied()
            .unwrap_or_default();
        // A standalone tile has no neighbours to supply the heat from
        // outside its bounds. Keep the source buffer in that case.
        let clip = cx.mode() != MapMode::Tile;
        let tile = cx.canonical();
        let grid = cx.subdivision_granularity();
        let line = grid.line.granularity_for_zoom_level(tile.z).max(grid.terrain);
        let fill = grid.fill.granularity_for_zoom_level(tile.z).max(grid.terrain);

        let has_rows = bucket.paint_property_binders.values().any(|b| b.interleaved_vertex_buffer.stride != 0);
        let mut row = 0;
        let (mut lines, mut fills, mut edges) = (None, None, None);
        for &i in &self.features {
            let feature = source_layer.feature(i)?;
            let geometry = feature.geometry()?;
            let kind = feature.feature_type();
            // Only emitted geometry needs a row. A polygon's interior and
            // its boundary share the same values and feature-state updates.
            let add = |features: &mut Vec<FeatureRowVertex>, count| {
                if features.len() == count {
                    return false;
                }
                features.resize(count, FeatureRowVertex { row });
                true
            };
            let emitted = if mode == HeatmapGeometryModeType::Point || kind == FeatureType::Point {
                bucket.add_points(&geometry);
                has_rows && add(bucket.features.get_mut(), bucket.vertices.len())
            } else if mode == HeatmapGeometryModeType::Polygon && kind == FeatureType::Polygon {
                let fills = fills.get_or_insert_with(|| ShapeBucket::new(Shape::Fill));
                let edges = edges.get_or_insert_with(|| ShapeBucket::new(Shape::Boundary));
                fills.add_polygons(edges, &geometry, fill, clip, grid.terrain > 1);
                let interior = has_rows && add(fills.features.get_mut(), fills.instances.len());
                let boundary = has_rows && add(edges.features.get_mut(), edges.instances.len());
                interior || boundary
            } else {
                let lines = lines.get_or_insert_with(|| ShapeBucket::new(Shape::Line));
                lines.add_lines(&geometry, kind == FeatureType::Polygon, line, clip);
                has_rows && add(lines.features.get_mut(), lines.instances.len())
            };
            if emitted {
                row += 1;
                cx.populate(&mut bucket.paint_property_binders, i, &feature, row as usize, None, None);
            }
            cx.index(i, &geometry);
        }
        bucket.shapes =
            [fills, edges, lines].into_iter().flatten().filter(|group| !group.instances.is_empty()).collect();
        Ok((!bucket.segments.is_empty() || !bucket.shapes.is_empty()).then_some(bucket))
    }
}
