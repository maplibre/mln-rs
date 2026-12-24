//! A raised line can be far from its footprint. Rebuild the candidate's
//! strip with the layout tessellator and test its projected triangles.

use glam::{DVec2, DVec3, Vec2};
use mln_engine::draw::RenderTile;
use mln_engine::layer::{Hit, LayerValues, QueryRegion};
use mln_style::constants::EXTENT;
use mln_style::expression::EvaluationContext;
use mln_style::feature::{GeometryCollection, GeometryTileFeature, Heights};
use mln_style::geometry::{FeatureType, Point};
use mln_style::layers::Line;
use mln_style::types::HeightMode;
use smallvec::SmallVec;

use super::mesh::{Elevation, LineLayoutVertex, LineOptions, LineScratch, Position, add_line};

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

enum Query {
    Point(DVec2),
    Area(SmallVec<[[DVec2; 3]; 2]>),
}

impl Query {
    fn new(region: &QueryRegion<'_>, height: f64) -> Self {
        if let [p] = region.screen {
            return Self::Point(DVec2::new(p.x, height - p.y));
        }
        // The intersection of two triangles is convex even for a query
        // polygon with several disjoint crossings of the stroke.
        Self::Area(crate::layers::tessellator::Tessellator::with_shared(|t| {
            t.triangulate(&[region.screen])
                .iter()
                .map(|indices| {
                    indices.map(|i| {
                        let p = region.screen[i as usize];
                        DVec2::new(p.x, height - p.y)
                    })
                })
                .collect()
        }))
    }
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
        let center = a.center * u + b.center * v + c.center * w;
        let inside = Bounds::TILE.contains(center) && self.parts().any(|part| part.contains(at.truncate()));
        (inside && self.visible(at, distance)).then_some(distance)
    }

    // The tile that owns the centerline answers for both halves of the
    // stroke at a shared edge. Only a world boundary or a finer tile can
    // cut off the extruded part of that stroke.
    fn parts(&self) -> impl Iterator<Item = Bounds> {
        let tile = self.region.tile_id.canonical;
        let wraps = self.region.view.world().wraps();
        self.region.mask.parts().iter().map(move |part| {
            let side = f64::from(EXTENT) / (1u64 << part.z) as f64;
            let mut min = DVec2::new(f64::from(part.x), f64::from(part.y)) * side;
            let mut max = min + DVec2::splat(side);
            for (axis, index) in [tile.x, tile.y].into_iter().enumerate() {
                let wrap = axis == 0 && wraps;
                if min[axis] == 0.0 && (wrap || index > 0) {
                    min[axis] = f64::NEG_INFINITY;
                }
                if max[axis] == f64::from(EXTENT) && (wrap || index + 1 < 1 << tile.z) {
                    max[axis] = f64::INFINITY;
                }
            }
            Bounds { min, max }
        })
    }

    fn visible(&self, at: DVec3, distance: f64) -> bool {
        let point = at.truncate() + self.translate;
        distance >= self.region.near_distance()
            && !self.region.projector.is_past_mercator_horizon(distance)
            && self.region.shows(Point::new(point.x, point.y), at.z)
    }

    fn distance(&self, triangle: [Vertex; 3], query: &Query) -> Option<f64> {
        let faces = match query {
            Query::Point(p) => return self.point(triangle, *p),
            Query::Area(faces) => faces,
        };
        let mut polygon = SmallVec::<[Vertex; 8]>::from_slice(&triangle);
        Bounds::TILE.clip(&mut polygon, |v| v.center);
        clip(&mut polygon, |v| v.distance - self.region.near_distance());
        if polygon.len() < 3 {
            return None;
        }

        let hit = self.parts().any(|part| {
            let mut drawn = polygon.clone();
            part.clip(&mut drawn, |v| v.position.truncate());
            drawn.len() >= 3 && faces.iter().any(|&face| self.overlap(&drawn, face))
        });
        if !hit {
            return None;
        }
        // Order the intersecting triangles by their centerline. Clipping
        // the centerline to the stroke's overlap would favor wider casings.
        polygon
            .iter()
            .map(|v| {
                let p = v.center + self.translate;
                self.region.projector.project_as_drawn(&Point::new(p.x, p.y), v.position.z).signed_distance_from_camera
            })
            .min_by(f64::total_cmp)
    }

    fn overlap(&self, drawn: &[Vertex], [a, b, c]: [DVec2; 3]) -> bool {
        let mut overlap = SmallVec::from_slice(drawn);
        let sign = (b - a).perp_dot(c - a).signum();
        for (from, to) in [(a, b), (b, c), (c, a)] {
            clip(&mut overlap, |v| sign * (to - from).perp_dot(v.screen - from) * v.distance);
            if overlap.len() < 3 {
                return false;
            }
        }
        // Terrain may hide the corners but leave the middle visible.
        overlap.iter().any(|v| self.visible(v.position, v.distance)) || {
            let n = overlap.len() as f64;
            self.visible(
                overlap.iter().map(|v| v.position).sum::<DVec3>() / n,
                overlap.iter().map(|v| v.distance).sum::<f64>() / n,
            )
        }
    }
}

struct Bounds {
    min: DVec2,
    max: DVec2,
}

impl Bounds {
    const TILE: Self = Self { min: DVec2::ZERO, max: DVec2::splat(EXTENT as f64) };

    fn contains(&self, p: DVec2) -> bool {
        let p = p + DVec2::splat(1e-8);
        p.cmpge(self.min).all() && p.cmplt(self.max).all()
    }

    fn clip(&self, polygon: &mut SmallVec<[Vertex; 8]>, at: impl Fn(Vertex) -> DVec2) {
        for axis in 0..2 {
            if self.min[axis].is_finite() {
                clip(polygon, |v| at(v)[axis] - self.min[axis]);
            }
            if self.max[axis].is_finite() {
                if polygon.iter().all(|&v| at(v)[axis] >= self.max[axis]) {
                    polygon.clear();
                    return;
                }
                clip(polygon, |v| self.max[axis] - at(v)[axis]);
            }
        }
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
    let query = Query::new(region, stroke.size.y);
    let Some(data) = region.data::<super::layer::RenderLineLayer>(&values.style.id) else { return Hit::Miss };
    let bucket = data.bucket;
    let Some(raised) = &bucket.heights else { return Hit::Miss };
    let layout = &bucket.layout;
    let context = EvaluationContext::with_zoom_feature(zoom, Some(feature))
        .with_canonical_tile_id(Some(&tile.canonical))
        .with_world(Some(view.world()))
        .with_global_state(region.global_state);
    let options = LineOptions::for_feature(
        layout,
        &context,
        feature.feature_type() == FeatureType::Polygon,
        region.tile_id.overscale_factor(),
    );
    let units_per_meter = raised.units_per_meter;
    let subdivision = &bucket.subdivision_granularity;
    let granularity = super::mesh::pieces(
        heights.mode,
        subdivision.line.granularity_for_zoom_level(tile.canonical.z),
        subdivision.terrain > 1,
    );
    let (mut positions, mut vertices, mut shown) = (Vec::new(), Vec::new(), Vec::new());
    let mut scratch = LineScratch::default();
    let mut meters = heights.meters.as_slice();
    let mut nearest = f64::INFINITY;
    for line in geometry.iter() {
        let Some(meters) = meters.split_off(..line.len()) else { return Hit::Miss };
        positions.clear();
        vertices.clear();
        shown.clear();
        let elevation = Elevation { meters, units_per_meter, granularity, vertices: &mut positions };
        add_line(&mut vertices, &mut Vec::new(), None, &mut scratch, line, &options, Some(elevation));
        shown.extend(positions.iter().zip(&vertices).map(|(&at, &v)| stroke.project(at, v)));
        for indices in &scratch.triangles {
            let triangle = indices.map(|i| shown[i as usize]);
            if let Some(distance) = stroke.distance(triangle, &query) {
                nearest = nearest.min(distance);
            }
        }
    }
    if nearest.is_finite() { Hit::At(nearest) } else { Hit::Miss }
}
