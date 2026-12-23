//! A raised line can be far from its footprint. Rebuild the candidate's
//! strip with the layout tessellator and test its projected triangles.

use glam::{DVec2, DVec3, Vec2};
use mln_engine::draw::RenderTile;
use mln_engine::geo::intersection_tests::polygons_intersect;
use mln_engine::layer::{Hit, LayerValues, QueryRegion};
use mln_style::PropertyEvaluationParameters;
use mln_style::constants::EXTENT;
use mln_style::expression::EvaluationContext;
use mln_style::feature::{GeometryCollection, GeometryTileFeature, Heights};
use mln_style::geometry::{FeatureType, Point};
use mln_style::layers::Line;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::types::HeightMode;
use smallvec::SmallVec;

use super::mesh::{Elevation, LineLayoutVertex, LineOptions, LineScratch, Position, add_line};
use crate::layers::segments::Indexed;
use crate::layers::tile_units_per_ground_meter;

#[derive(Clone, Copy)]
struct Vertex {
    // Tile position before translation, and height in meters.
    position: DVec3,
    center: DVec2,
    // The shader's distance coordinates, including the ends of round caps.
    normal: DVec2,
    screen: DVec2,
    distance: f64,
}

struct Stroke<'a> {
    region: &'a QueryRegion<'a>,
    translate: DVec2,
    half_width: f64,
    offset: f64,
    relative: bool,
    size: DVec2,
}

impl Stroke<'_> {
    fn project(&self, at: Position, vertex: LineLayoutVertex) -> Vertex {
        let [x, y] = at.xy;
        let center = Point::new(f64::from(x), f64::from(y));
        let scale = self.region.projector.map_aligned_scale_at(&center) * f64::from(self.region.pixels_to_tile_units);
        let normal = DVec2::new(f64::from(vertex.a1[0] & 1), f64::from((vertex.a1[1] & 1) * 2 - 1));
        let extrude = DVec2::new(f64::from(vertex.a2[0]) - 128.0, f64::from(vertex.a2[1]) - 128.0);
        let offset = DVec2::from_array(vertex.a3.map(f64::from));
        let point = DVec2::new(center.x, center.y)
            + (extrude * self.half_width - offset * self.offset * normal.y) * (scale / 63.0);
        let ground = if self.relative { self.region.ground_height(Point::new(x, y)) } else { 0.0 };
        let height = ground + f64::from(at.z);
        let drawn = point + self.translate;
        let shown = self.region.projector.project_as_drawn(&Point::new(drawn.x, drawn.y), height);
        let screen = (DVec2::new(shown.point.x, shown.point.y) + 1.0) * 0.5 * self.size;
        Vertex {
            position: point.extend(height),
            center: DVec2::new(center.x, center.y),
            normal,
            screen,
            distance: shown.signed_distance_from_camera,
        }
    }

    /// Intersect a sight line in homogeneous coordinates. This also handles
    /// a triangle that straddles the eye plane, where dividing by W first
    /// would put the triangle on the other side of the screen.
    fn point(&self, triangle: [Vertex; 3], p: DVec2) -> Option<f64> {
        let [a, b, c] = triangle.map(|v| (v.screen - p) * v.distance);
        let weights = DVec3::new(b.perp_dot(c), c.perp_dot(a), a.perp_dot(b));
        let weights = weights / weights.element_sum();
        if !weights.is_finite() || weights.min_element() < -1e-8 {
            return None;
        }
        let [a, b, c] = triangle;
        let [u, v, w] = weights.to_array();
        let normal = a.normal * u + b.normal * v + c.normal * w;
        if normal.length_squared() > 1.0 + 1e-8 {
            return None;
        }
        let at = a.position * u + b.position * v + c.position * w;
        let distance = a.distance * u + b.distance * v + c.distance * w;
        // A feature crossing a tile boundary is indexed by its
        // centerline. Query the tile owning the center, including where
        // half the ribbon spills across an edge.
        let center = a.center * u + b.center * v + c.center * w;
        let extent = f64::from(EXTENT);
        (center.min_element() >= -1e-8 && center.max_element() < extent - 1e-8 && self.visible(at, distance))
            .then_some(distance)
    }

    fn visible(&self, at: DVec3, distance: f64) -> bool {
        let point = at.truncate() + self.translate;
        distance >= self.region.near_distance()
            && !self.region.projector.is_past_mercator_horizon(distance)
            && self.region.shows(Point::new(point.x, point.y), at.z)
    }

    fn distance(&self, triangle: [Vertex; 3], query: &[Vec2]) -> Option<f64> {
        if let [point] = query {
            return self.point(triangle, point.as_dvec2());
        }
        let mut polygon = SmallVec::<[Vertex; 8]>::from_slice(&triangle);
        let extent = f64::from(EXTENT);
        for axis in 0..2 {
            clip(&mut polygon, |v| v.center[axis]);
            if polygon.iter().all(|v| v.center[axis] >= extent) {
                return None;
            }
            clip(&mut polygon, |v| extent - v.center[axis]);
        }
        clip(&mut polygon, |v| v.distance - self.region.near_distance());
        let screen: SmallVec<[Vec2; 8]> = polygon.iter().map(|v| v.screen.as_vec2()).collect();
        if screen.len() < 3 || !polygons_intersect(query, &screen) {
            return None;
        }
        // Order by the centerline so the width of a casing cannot put
        // it ahead of its stroke in a box query.
        polygon
            .iter()
            .filter(|v| self.visible(v.position, v.distance))
            .map(|v| {
                let center = v.center + self.translate;
                self.region
                    .projector
                    .project_as_drawn(&Point::new(center.x, center.y), v.position.z)
                    .signed_distance_from_camera
            })
            .min_by(f64::total_cmp)
    }
}

/// Clip an area query's triangle before the perspective divide.
fn clip(polygon: &mut SmallVec<[Vertex; 8]>, side: impl Fn(Vertex) -> f64) {
    let Some(mut a) = polygon.last().copied() else { return };
    if polygon.iter().all(|&v| side(v) >= 0.0) {
        return;
    }
    let mut result = SmallVec::new();
    for &b in &*polygon {
        let (from, to) = (side(a), side(b));
        if (from >= 0.0) != (to >= 0.0) {
            let t = from / (from - to);
            let distance = a.distance + (b.distance - a.distance) * t;
            let screen = (a.screen * a.distance).lerp(b.screen * b.distance, t) / distance;
            result.push(Vertex {
                position: a.position.lerp(b.position, t),
                center: a.center.lerp(b.center, t),
                normal: a.normal.lerp(b.normal, t),
                screen,
                distance,
            });
        }
        if to >= 0.0 {
            result.push(b);
        }
        a = b;
    }
    *polygon = result;
}

pub(crate) fn hit(
    values: &LayerValues<Line>,
    region: &QueryRegion<'_>,
    feature: &dyn GeometryTileFeature,
    geometry: &GeometryCollection,
    heights: &Heights,
    width: f32,
    offset: f32,
) -> Hit {
    let tile = region.tile_id.to_unwrapped();
    let view = region.view;
    let zoom = f64::from(region.tile_id.overscaled_z);
    let paint = &values.evaluated.paint;
    let translation = RenderTile::tile_unit_translation(
        &tile,
        *paint.line_translate.uniform(),
        *paint.line_translate_anchor.uniform(),
        view,
    );
    let size = view.size();
    let stroke = Stroke {
        region,
        translate: Vec2::from_array(translation).as_dvec2(),
        half_width: f64::from(width) / 2.0,
        offset: f64::from(offset),
        relative: heights.mode == HeightMode::Ground,
        size: DVec2::new(f64::from(size.width), f64::from(size.height)),
    };
    let query: SmallVec<[Vec2; 5]> =
        region.screen.iter().map(|p| Vec2::new(p.x as f32, (stroke.size.y - p.y) as f32)).collect();
    let mut parameters = PropertyEvaluationParameters::new(zoom);
    parameters.canonical = Some(tile.canonical);
    parameters.global_state = region.global_state.cloned().map(std::sync::Arc::new);
    let layout = values.style.layout.evaluate(&parameters);
    let context = EvaluationContext::with_zoom_feature(zoom, Some(feature))
        .with_canonical_tile_id(Some(&tile.canonical))
        .with_world(Some(view.world()))
        .with_global_state(region.global_state);
    let options = LineOptions::for_feature(
        &layout,
        &context,
        feature.feature_type() == FeatureType::Polygon,
        region.tile_id.overscale_factor(),
    );
    let units_per_meter = tile_units_per_ground_meter(view.world(), &tile.canonical);
    let granularity = if view.is_globe() {
        SubdivisionGranularitySetting::globe().line.granularity_for_zoom_level(tile.canonical.z)
    } else {
        1
    };
    let granularity = super::mesh::pieces(heights.mode, granularity, region.ground.is_some());
    let (mut positions, mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut strip = Indexed { indexes: &mut indexes, segments: &mut segments };
    let mut scratch = LineScratch::default();
    let mut meters = heights.meters.as_slice();
    for line in geometry.iter() {
        let Some(meters) = meters.split_off(..line.len()) else { return Hit::Miss };
        let elevation = Elevation { meters, units_per_meter, granularity, vertices: &mut positions };
        add_line(&mut vertices, &mut Vec::new(), &mut strip, &mut scratch, line, &options, Some(elevation));
    }
    let shown: Vec<_> = positions.into_iter().zip(vertices).map(|(at, v)| stroke.project(at, v)).collect();
    let mut nearest = f64::INFINITY;
    for segment in segments {
        let range = segment.index_offset..segment.index_offset + segment.index_length;
        for indices in indexes[range].as_chunks::<3>().0 {
            let triangle = indices.map(|i| shown[segment.vertex_offset + usize::from(i)]);
            if let Some(distance) = stroke.distance(triangle, &query) {
                nearest = nearest.min(distance);
            }
        }
    }
    if nearest.is_finite() { Hit::At(nearest) } else { Hit::Miss }
}
