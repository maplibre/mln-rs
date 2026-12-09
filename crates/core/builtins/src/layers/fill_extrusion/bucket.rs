// The vertices and indices are `GeometryVec`s, which a worker fills and the
// bucket's upload moves into the context's stores, which its draws read.
//
// The binders write one row of paint values per feature
// (`mln_engine::draw::rows`), and where a layer has rows, each vertex names
// its feature's row: in place of its edge distance, which only a pattern
// reads, where no layer has a pattern and the rows fit in 16 bits, and else
// in a word of its own (`FillExtrusionRowVertex`).

use std::f64::consts::PI;

use mln_engine::camera::View;
use mln_engine::draw::rows::{pad_layer_rows, upload_rows};
use mln_engine::geo::constants::{EARTH_RADIUS_M, M2PI};
use mln_engine::layer::binders::{CrossFadedPaintPropertyBinder, LayerBinders, PaintPropertyBinder, PatternLayerMap};
use mln_engine::layer::{Bucket, BuildCx, EvaluatedLayer, GeometryVec, Upload};
use mln_engine::tile::geometry_tile_data::limit_holes;
use mln_style::constants::EXTENT;
use mln_style::crs::WorldMapping;
use mln_style::expression::Image;
use mln_style::feature::{GeometryCollection, GeometryCoordinates, GeometryTileFeature, classify_rings};
use mln_style::geometry::{FeatureType, Point};
use mln_style::layers::FillExtrusion;
use mln_style::layers::fill_extrusion_layer_properties::{FillExtrusionLayoutProperties, FillExtrusionPaintProperties};
use mln_style::property::evaluated::Evaluated;
use mln_style::property::stage::PossiblyEvaluated;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::tile_id::CanonicalTileID;
use mln_style::types::LightAnchorType;
use mln_style::{PropertyEvaluationParameters, StyleValue as _};

use super::elevation::{FillExtrusionColorBinder, add_elevation_colors};
use super::rings::{is_boundary_edge, is_entirely_outside, round_polygon_corners};
use crate::layers::fill_extrusion::layer::instanced_walls;
use crate::layers::pattern_layout::PatternLayoutSpec;
use crate::layers::segments::{Indexed, MAX_SEGMENT_VERTICES, SegmentBase};
use crate::layers::subdivision::{SubdividedPolygon, subdivide_polygon, subdivide_vertex_line};
use crate::layers::tessellator::Tessellator;

mln_engine::paint_property_binders!(
    pub struct FillExtrusionBinders for FillExtrusionPaintProperties<PossiblyEvaluated> {
        // The color, the translation and the pattern first, so that each
        // one's first four words start a texel of the rows' texture, and
        // each number's two words share one.
        fill_extrusion_color: FillExtrusionColorBinder => ["color"],
        fill_extrusion_translate: PaintPropertyBinder<[f32; 2]> => ["translate"],
        fill_extrusion_pattern: CrossFadedPaintPropertyBinder<Image> => ["pattern_from", "pattern_to", "pattern_pixel_ratio"],
        fill_extrusion_base: PaintPropertyBinder<f32> => ["base"],
        fill_extrusion_height: PaintPropertyBinder<f32> => ["height"],
        fill_extrusion_opacity: PaintPropertyBinder<f32> => ["opacity"],
    }
);

/// A vertex of the roof, and the wall instance from it to the next vertex of
/// its ring. In a bucket whose layers have rows and no pattern, `a2[1]`
/// holds the row of its feature rather than its edge distance.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct FillExtrusionLayoutVertex {
    pub(crate) a1: [i16; 2],
    pub(crate) a2: [u16; 2],
}

mln_engine::vertex_attributes!(FillExtrusionLayoutVertex {
    a1 => "pos": Short2,
    a2 => "decimals_ed": UShort2,
});

/// A [`FillExtrusionLayoutVertex`] with the row of its feature in the
/// binders' rows, the vertex of a bucket where a layer has a property whose
/// value varies by feature and the edge distance can't hold the row: where a
/// layer has a pattern, or the rows don't fit in 16 bits. The row is in the
/// vertex rather than in a buffer of its own, so that the pulled walls,
/// which read their vertices by index from the few buffers a program can
/// read so, read it with the rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct FillExtrusionRowVertex {
    pub(crate) a1: [i16; 2],
    pub(crate) a2: [u16; 2],
    pub(crate) feature: u32,
}

mln_engine::vertex_attributes!(FillExtrusionRowVertex {
    a1 => "pos": Short2,
    a2 => "decimals_ed": UShort2,
    feature => "feature": UInt,
});

/// A vertex a bucket lays out: [`FillExtrusionLayoutVertex`], or
/// [`FillExtrusionRowVertex`] where a layer has rows.
pub(crate) trait ExtrusionVertex: bytemuck::Pod {
    /// The corner of a wall quad and the vertex its wall starts at.
    type Wall: bytemuck::Pod;

    /// `vertex`, of the feature whose row is `row`.
    fn new(vertex: FillExtrusionLayoutVertex, row: u32) -> Self;

    /// The wall vertex at `corner` of the wall from this vertex.
    fn wall(self, corner: FillExtrusionStaticVertex) -> Self::Wall;
}

impl ExtrusionVertex for FillExtrusionLayoutVertex {
    type Wall = FillExtrusionWallVertex;

    fn new(vertex: FillExtrusionLayoutVertex, _row: u32) -> Self {
        vertex
    }

    fn wall(self, corner: FillExtrusionStaticVertex) -> FillExtrusionWallVertex {
        FillExtrusionWallVertex { corner, vertex: self }
    }
}

impl ExtrusionVertex for FillExtrusionRowVertex {
    type Wall = FillExtrusionWallRowVertex;

    fn new(vertex: FillExtrusionLayoutVertex, row: u32) -> Self {
        FillExtrusionRowVertex { a1: vertex.a1, a2: vertex.a2, feature: row }
    }

    fn wall(self, corner: FillExtrusionStaticVertex) -> FillExtrusionWallRowVertex {
        FillExtrusionWallRowVertex { corner, vertex: self }
    }
}

/// The point an extrusion of `polygon` stands on over terrain: the floored
/// mean of the vertices of its rings, holes too, each ring's closing vertex
/// left out.
pub(crate) fn polygon_centroid<R: AsRef<[Point<i16>]>>(polygon: &[R]) -> [i16; 2] {
    let (mut x, mut y, mut count) = (0i64, 0i64, 0i64);
    for ring in polygon {
        let ring = ring.as_ref();
        let closed = ring.len() > 1 && ring.first() == ring.last();
        for p in &ring[..ring.len() - usize::from(closed)] {
            x += i64::from(p.x);
            y += i64::from(p.y);
            count += 1;
        }
    }
    let count = count.max(1);
    [x.div_euclid(count) as i16, y.div_euclid(count) as i16]
}

/// A corner of the wall quad every instance draws: x picks the instance's
/// vertex (0) or the next one (1), y the base (0) or the top (1).
pub(crate) type FillExtrusionStaticVertex = [i16; 2];

/// A corner of a wall drawn without instancing, and the outline vertex the
/// wall starts at. A wall reads the next outline vertex four corners
/// further on.
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct FillExtrusionWallVertex {
    pub(crate) corner: FillExtrusionStaticVertex,
    pub(crate) vertex: FillExtrusionLayoutVertex,
}

/// [`FillExtrusionWallVertex`] of a [`FillExtrusionRowVertex`].
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct FillExtrusionWallRowVertex {
    pub(crate) corner: FillExtrusionStaticVertex,
    pub(crate) vertex: FillExtrusionRowVertex,
}

pub(crate) use mln_engine::draw::EvaluatedLight;

/// The quads of the walls of `vertices`: each vertex with each corner of the
/// static quad, in its order. The quad of the wall from a vertex is its four
/// corners, and the next four are the next vertex's.
pub(crate) fn wall_quad_vertices<V: ExtrusionVertex>(vertices: &[V]) -> Vec<V::Wall> {
    let corners = crate::layers::fill_extrusion::fill_extrusion_vertices();
    vertices.iter().flat_map(|&vertex| corners.iter().map(move |&corner| vertex.wall(corner))).collect()
}

#[derive(Clone, mln_wire::Wire)]
pub(crate) struct FillExtrusionBucket {
    pub(crate) layout: FillExtrusionLayoutProperties<PossiblyEvaluated>,

    /// The vertices, which name their features' rows in place of their edge
    /// distances where a layer has rows, and the row vertices of a bucket
    /// whose rows they can't hold: one of the two is empty.
    pub(crate) vertices: GeometryVec<FillExtrusionLayoutVertex>,
    pub(crate) row_vertices: GeometryVec<FillExtrusionRowVertex>,
    /// Each polygon's centroid ([`polygon_centroid`]), which its extrusion
    /// stands on over terrain, with the number of `vertices` it laid out,
    /// in their order.
    pub(crate) centroids: Vec<([i16; 2], u32)>,
    pub(crate) triangles: GeometryVec<u16>,
    pub(crate) triangle_segments: Vec<SegmentBase>,
    pub(crate) subdivision_granularity: SubdivisionGranularitySetting,

    pub(crate) paint_property_binders: LayerBinders<FillExtrusionBinders>,
    /// Whether a layer has a property whose value varies by feature, so
    /// that the binders write a row per feature; whether `vertices` hold
    /// the rows in place of their edge distances; and the rows they have.
    #[wire(skip)]
    has_rows: bool,
    #[wire(skip)]
    edge_rows: bool,
    #[wire(skip)]
    rows: usize,
}

/// The tile units in a meter at the center of `tile`, the scale that
/// distances in meters on its features take.
pub(crate) fn tile_units_per_meter(tile: &CanonicalTileID) -> f64 {
    let tiles = 2f64.powi(i32::from(tile.z));
    let latitude = (PI * (1.0 - 2.0 * (f64::from(tile.y) + 0.5) / tiles)).sinh().atan();
    f64::from(EXTENT) * tiles / (latitude.cos() * M2PI * EARTH_RADIUS_M)
}

/// The direction of the normal each vertex of `ring` gives the walls on
/// either side of it, for lighting that blends across a rounded corner. Where
/// the ring turns by under 35°, the walls share a wall's own normal if it is
/// at least twice as long as the other, and otherwise the sum of both walls'
/// normals weighted by their lengths. At a sharper turn, or next to an edge
/// that `has_wall` rejects, each wall keeps its own (`None`). A closed ring's
/// first and last vertex join its last and first wall.
fn shared_wall_normals(
    ring: &[Point<i16>],
    has_wall: impl Fn(Point<i16>, Point<i16>) -> bool,
) -> Vec<Option<Point<f64>>> {
    let n = ring.len();
    // The normal of the wall from vertex i to vertex i + 1, as long as it.
    let perps: Vec<Option<Point<f64>>> = ring
        .windows(2)
        .map(|edge| {
            has_wall(edge[0], edge[1]).then(|| {
                Point::new(-(f64::from(edge[1].y) - f64::from(edge[0].y)), f64::from(edge[1].x) - f64::from(edge[0].x))
            })
        })
        .collect();
    let closed = n > 2 && ring[0] == ring[n - 1];
    (0..n)
        .map(|i| {
            let incoming = if i > 0 {
                perps[i - 1]
            } else if closed {
                perps[n - 2]
            } else {
                None
            };
            let outgoing = if i + 1 < n {
                perps[i]
            } else if closed {
                perps[0]
            } else {
                None
            };
            let (a, b) = (incoming?, outgoing?);
            let (len_a, len_b) = (a.x.hypot(a.y), b.x.hypot(b.y));
            if a.x * b.x + a.y * b.y < mln_style::math::deg2rad(35.0).cos() * len_a * len_b {
                None
            } else if len_a >= 2.0 * len_b {
                Some(a)
            } else if len_b >= 2.0 * len_a {
                Some(b)
            } else {
                Some(Point::new(a.x + b.x, a.y + b.y))
            }
        })
        .collect()
}

/// The distance from `a` to `b`, cast to `u16` through a wider integer,
/// keeping the low bits.
fn dist_u16(a: Point<f64>, b: Point<f64>) -> u16 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    ((dx * dx + dy * dy).sqrt() as i64) as u16
}

impl FillExtrusionBucket {
    #[must_use]
    /// A bucket with no features of the layers of `paint_property_binders`,
    /// laid out as `layout` says and split as `subdivision_granularity`
    /// says, of which a layer has a `pattern` or none does.
    pub(crate) fn new(
        layout: FillExtrusionLayoutProperties<PossiblyEvaluated>,
        mut paint_property_binders: LayerBinders<FillExtrusionBinders>,
        subdivision_granularity: SubdivisionGranularitySetting,
        pattern: bool,
    ) -> Self {
        let has_rows = pad_layer_rows(&mut paint_property_binders);
        FillExtrusionBucket {
            layout,
            vertices: GeometryVec::default(),
            row_vertices: GeometryVec::default(),
            centroids: Vec::new(),
            triangles: GeometryVec::default(),
            triangle_segments: Vec::new(),
            subdivision_granularity,
            paint_property_binders,
            has_rows,
            edge_rows: has_rows && !pattern,
            rows: 0,
        }
    }

    /// A vertex at `p`, whose wall to the next vertex is drawn unless
    /// `is_discarded`. Its walls share `shared_normal`, if any, where they
    /// meet.
    #[must_use]
    pub(crate) fn layout_vertex(
        p: Point<i16>,
        edge_distance: u16,
        is_discarded: bool,
        shared_normal: Option<Point<f64>>,
    ) -> FillExtrusionLayoutVertex {
        // The shared normal's angle from -π, in 2^14ths of a turn, above a
        // bit that says there is one.
        let normal = shared_normal.map_or(0, |n| {
            let turn = n.y.atan2(n.x) / M2PI + 0.5;
            (((turn * 16384.0).round() as u16 % 16384) << 2) | 2
        });
        FillExtrusionLayoutVertex {
            a1: [p.x, p.y],
            // The edge distance, which fill-extrusion patterns wrap along.
            a2: [normal | u16::from(is_discarded), edge_distance],
        }
    }

    /// Whether its vertices name their features' rows
    /// ([`FillExtrusionRowVertex`]), as where a layer has rows.
    #[must_use]
    pub(crate) fn has_row_vertices(&self) -> bool {
        !self.row_vertices.is_empty()
    }

    /// The number of its vertices, of either kind.
    #[must_use]
    pub(crate) fn vertex_count(&self) -> usize {
        self.vertices.len() + self.row_vertices.len()
    }

    /// Appends the outline of `polygon`: each vertex of a ring is a wall
    /// instance up to the next one, the last vertex ends the ring. Edges on
    /// the lines the tile was clipped at have no walls, and neither do rings
    /// in the tile's buffer, which the neighbouring tile draws. With rounded
    /// corners, the walls of an arc share their normals.
    fn add_outline<V: ExtrusionVertex, R: AsRef<[Point<i16>]>>(
        rounded: bool,
        vertices: &mut Vec<V>,
        polygon: &[R],
        row: u32,
    ) {
        for ring in polygon {
            let ring = ring.as_ref();
            let outside = is_entirely_outside(ring);
            let normals = rounded.then(|| shared_wall_normals(ring, |a, b| a != b && !is_boundary_edge(a, b)));
            let mut edge_distance: usize = 0;
            for (i, &p) in ring.iter().enumerate() {
                let next = ring.get(i + 1).copied();
                let is_discarded = outside || next.is_none_or(|next| is_boundary_edge(p, next));
                let p1 = Point::new(f64::from(p.x), f64::from(p.y));
                let p2 = next.map(|p| Point::new(f64::from(p.x), f64::from(p.y)));

                let shared_normal = normals.as_ref().and_then(|normals| normals[i]);
                vertices.push(V::new(Self::layout_vertex(p, edge_distance as u16, is_discarded, shared_normal), row));

                // Walls that aren't drawn don't move the pattern along.
                if let Some(p2) = p2.filter(|_| !is_discarded) {
                    let dist = usize::from(dist_u16(p1, p2));
                    if edge_distance + dist > usize::from(u16::MAX) {
                        edge_distance = 0;
                    }

                    edge_distance += dist;
                }
            }
        }
    }

    /// Adds the walls and the roof of one polygon, an outer ring and its
    /// holes. The roof's vertices are the outline's, unless it is the
    /// globe's subdivided `roof`, which has vertices of its own.
    fn add_polygon<R: AsRef<[Point<i16>]>>(
        &mut self,
        polygon: &[R],
        roof: Option<&SubdividedPolygon>,
        tessellator: &mut Tessellator,
        row: u32,
    ) {
        if self.edge_rows && row > u32::from(u16::MAX) {
            self.move_rows_to_row_vertices();
        }
        let rounded = *self.layout.fill_extrusion_rounded_corner_distance.uniform() > 0.0;
        let triangles = Indexed { indexes: self.triangles.get_mut(), segments: &mut self.triangle_segments };
        if self.has_rows && !self.edge_rows {
            Self::add_polygon_to(rounded, self.row_vertices.get_mut(), triangles, polygon, roof, tessellator, row);
            return;
        }
        let vertices = self.vertices.get_mut();
        let first = vertices.len();
        Self::add_polygon_to(rounded, vertices, triangles, polygon, roof, tessellator, row);
        if self.edge_rows {
            for vertex in &mut vertices[first..] {
                vertex.a2[1] = row as u16;
            }
        }
    }

    /// Moves the vertices, which hold their features' rows in place of
    /// their edge distances, to row vertices, for a row past what 16 bits
    /// hold. No layer has a pattern, which alone reads the edge distances.
    fn move_rows_to_row_vertices(&mut self) {
        let vertices = std::mem::take(self.vertices.get_mut());
        self.row_vertices.get_mut().extend(vertices.into_iter().map(|vertex| FillExtrusionRowVertex {
            a1: vertex.a1,
            a2: [vertex.a2[0], 0],
            feature: u32::from(vertex.a2[1]),
        }));
        self.edge_rows = false;
    }

    /// [`Self::add_polygon`] into `vertices` and `triangles`.
    fn add_polygon_to<V: ExtrusionVertex, R: AsRef<[Point<i16>]>>(
        rounded: bool,
        vertices: &mut Vec<V>,
        mut triangles: Indexed<'_>,
        polygon: &[R],
        roof: Option<&SubdividedPolygon>,
        tessellator: &mut Tessellator,
        row: u32,
    ) {
        let first = vertices.len();
        Self::add_outline(rounded, vertices, polygon, row);
        // A roof vertex of its own draws no wall.
        let roof_vertex = |p: Point<i16>| V::new(Self::layout_vertex(p, 0, true, None), row);
        if let Some(roof) = roof {
            let roof_first = vertices.len();
            vertices.extend(roof.vertices.iter().map(|&p| roof_vertex(p)));
            // The roof's mesh starts at the outline when both fit in a
            // segment, so that the next polygon's roof, after its own
            // outline, continues the segment rather than starting one: a
            // segment is a draw.
            let mesh_first = if vertices.len() - first <= MAX_SEGMENT_VERTICES { first } else { roof_first };
            let skip = (roof_first - mesh_first) as u32;
            triangles.add(vertices, mesh_first, roof.triangles.iter().map(|triangle| triangle.map(|i| i + skip)));
        } else {
            // A roof too large for a segment copies the vertices it
            // spreads over several, and copies of the outline's would
            // draw walls: it gets vertices of its own.
            let roof_first = if vertices.len() - first <= MAX_SEGMENT_VERTICES {
                first
            } else {
                let roof_first = vertices.len();
                vertices.extend(polygon.iter().flat_map(|ring| ring.as_ref().iter().map(|&p| roof_vertex(p))));
                roof_first
            };
            // Counter-clockwise.
            let roof = tessellator.triangulate(polygon).iter().map(|&[a, b, c]| [a, c, b]);
            triangles.add(vertices, roof_first, roof);
        }
    }

    #[must_use]
    pub(crate) fn light_color(light: &EvaluatedLight) -> [f32; 3] {
        let [r, g, b, _] = light.color.uniform().to_premultiplied();
        [r, g, b]
    }

    pub(crate) fn light_position(light: &EvaluatedLight, state: &View) -> [f32; 3] {
        let light_pos = glam::Vec3::from_array(light.position.uniform().cartesian());
        if *light.anchor.uniform() == LightAnchorType::Viewport {
            // A viewport-anchored light turns with the map.
            (glam::Mat3::from_rotation_z(-state.angle() as f32) * light_pos).to_array()
        } else {
            light_pos.to_array()
        }
    }

    /// The light of [`Self::light_position`] in the unit sphere's frame. On
    /// the globe, the light falls on the map's center as it does on the flat
    /// map: from the same direction in the frame of the sphere's surface
    /// there, whose x points east, y south and z up.
    pub(crate) fn globe_light_position(light: &EvaluatedLight, state: &View) -> [f32; 3] {
        let [x, y, z] = Self::light_position(light, state).map(f64::from);
        let center = state.center(mln_style::geo::WrapMode::Unwrapped);
        let (sin_lng, cos_lng) = center.longitude().to_radians().sin_cos();
        let (sin_lat, cos_lat) = center.latitude().to_radians().sin_cos();
        let east = glam::DVec3::new(cos_lng, 0.0, -sin_lng);
        let south = glam::DVec3::new(sin_lng * sin_lat, -cos_lat, cos_lng * sin_lat);
        let up = glam::DVec3::new(sin_lng * cos_lat, sin_lat, cos_lng * cos_lat);
        (east * x + south * y + up * z).as_vec3().to_array()
    }

    #[must_use]
    pub(crate) fn light_intensity(light: &EvaluatedLight) -> f32 {
        *light.intensity.uniform()
    }
}

impl FillExtrusionBucket {
    /// Whether the bucket has anything to draw.
    #[must_use]
    pub(crate) fn has_data(&self) -> bool {
        !self.triangle_segments.is_empty()
    }

    /// Adds the extrusions of the polygons of `geometry`, a feature's in
    /// the tile `canonical`, whose row is `row` where a layer has rows.
    pub(crate) fn add_geometry(
        &mut self,
        geometry: &GeometryCollection,
        canonical: &CanonicalTileID,
        tessellator: &mut Tessellator,
        row: u32,
    ) {
        for mut polygon in classify_rings(geometry) {
            // Optimize polygons with many interior rings for earcut
            // tessellation.
            limit_holes(&mut polygon, 500);
            let centroid = polygon_centroid(&polygon);

            let rounded_corner_distance = f64::from(*self.layout.fill_extrusion_rounded_corner_distance.uniform());
            if rounded_corner_distance > 0.0 {
                polygon = round_polygon_corners(&polygon, rounded_corner_distance * tile_units_per_meter(canonical));
            }

            // The neighbouring tile draws a polygon that lies in this tile's
            // buffer.
            if polygon.first().is_none_or(|outer| is_entirely_outside(outer)) {
                continue;
            }

            // On the globe the walls follow subdivided rings and the roof is a
            // subdivided mesh of its own.
            let granularity = self.subdivision_granularity.fill.granularity_for_zoom_level(canonical.z);
            let first = self.vertex_count();
            if granularity >= 2 {
                let subdivided_rings: Vec<GeometryCoordinates> =
                    polygon.iter().map(|ring| subdivide_vertex_line(ring, granularity, true)).collect();
                let roof = subdivide_polygon(&polygon, canonical, granularity, false, tessellator);
                self.add_polygon(&subdivided_rings, Some(&roof), tessellator, row);
            } else {
                self.add_polygon(&polygon[..], None, tessellator, row);
            }
            self.centroids.push((centroid, (self.vertex_count() - first) as u32));
        }
    }
}

impl Bucket for FillExtrusionBucket {
    fn upload(&mut self, up: &mut Upload<'_>) {
        // Walls that aren't instances of the static quad are quads of their
        // own, made of the vertices before those move.
        let quads = up.caps().is_some_and(|caps| !instanced_walls(caps));
        if self.has_row_vertices() {
            if quads {
                up.derive(&self.row_vertices, wall_quad_vertices);
            }
            up.vec(&mut self.row_vertices);
        } else {
            if quads {
                up.derive(&self.vertices, wall_quad_vertices);
            }
            up.vec(&mut self.vertices);
        }
        up.indexes(&mut self.triangles);
        upload_rows(up, &mut self.paint_property_binders);
    }
}

/// The pattern layout of fill-extrusion layers, which have no sort key.
pub(crate) struct FillExtrusionLayoutSpec;

impl PatternLayoutSpec for FillExtrusionLayoutSpec {
    type Type = FillExtrusion;
    type Bucket = FillExtrusionBucket;
    type Layout = FillExtrusionLayoutProperties<PossiblyEvaluated>;

    fn evaluate_layout(
        layer: &EvaluatedLayer<FillExtrusion>,
        parameters: &PropertyEvaluationParameters,
    ) -> Self::Layout {
        layer.style.layout.evaluate(parameters)
    }

    fn pattern_property(layer: &EvaluatedLayer<FillExtrusion>) -> &Evaluated<Image> {
        &layer.paint.fill_extrusion_pattern
    }

    fn draws(feature: &dyn GeometryTileFeature) -> bool {
        // Only polygons have an area to extrude.
        feature.feature_type() == FeatureType::Polygon
    }

    fn sorted(_leader: &EvaluatedLayer<FillExtrusion>) -> bool {
        // Fill extrusions have no sort key.
        false
    }

    fn sort_key(
        _layout: &Self::Layout,
        _feature: &dyn GeometryTileFeature,
        _zoom: f64,
        _canonical: &CanonicalTileID,
        _world: &WorldMapping,
    ) -> f32 {
        // SortKeyPropertyType = void
        0.0
    }

    fn create_bucket(layout: &Self::Layout, cx: &BuildCx<'_, FillExtrusion>) -> FillExtrusionBucket {
        // The draws of a layer with a pattern, as they decide it.
        let pattern = cx.layers().iter().any(|layer| !layer.style.paint.fill_extrusion_pattern.value.is_undefined());
        FillExtrusionBucket::new(layout.clone(), cx.binders(), cx.subdivision_granularity(), pattern)
    }

    fn add_feature(
        bucket: &mut FillExtrusionBucket,
        cx: &BuildCx<'_, FillExtrusion>,
        index: usize,
        feature: &dyn GeometryTileFeature,
        geometry: &GeometryCollection,
        patterns: &PatternLayerMap,
        tessellator: &mut Tessellator,
    ) {
        let first = bucket.vertex_count();
        // A feature's values take a row, which its vertices name.
        let row = bucket.rows;
        bucket.add_geometry(geometry, cx.canonical(), tessellator, row as u32);
        if !bucket.has_rows || bucket.vertex_count() == first {
            return;
        }
        bucket.rows += 1;
        cx.populate(&mut bucket.paint_property_binders, index, feature, bucket.rows, None, Some(patterns));
        let by_elevation = bucket.paint_property_binders.values().any(|b| b.fill_extrusion_color.elevation().is_some());
        if by_elevation {
            add_elevation_colors(bucket.paint_property_binders.iter_mut(), cx, feature, row..bucket.rows);
        }
    }

    fn has_data(bucket: &FillExtrusionBucket) -> bool {
        bucket.has_data()
    }
}

#[cfg(test)]
#[path = "bucket_test.rs"]
mod tests;
