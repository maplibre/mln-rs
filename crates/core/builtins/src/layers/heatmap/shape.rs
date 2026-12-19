//! A line integrates the Gaussian between its endpoints. Splitting
//! a segment at a vertex or tile boundary preserves the integral.
//!
//! A Gaussian convolved with a polygon is its solid fill minus a boundary
//! integral. In polar coordinates about the fragment, the Gaussian mass
//! beyond radius r per radian is exp(-r²/2) / (2π), in units of sigma.
//! Each directed edge subtracts that tail on the inside and adds it on the
//! outside. Oppositely directed edges of adjacent tile pieces cancel.
//!
//! A polygon much smaller than its kernel convolves to almost the same as
//! a rectangle of the same area and second moments, which is separable and
//! needs no boundary. Each polygon also stores that rectangle, a blob, and
//! the shader draws either the blob or the fill and boundary, by the
//! polygon's size against the kernel's.
//!
//! Adding many short edges to a fill loses their tails at half precision.
//! Keep points in red, multiples of 1/256 in green (exact through 8), and
//! the signed remainder in blue. On unsigned targets red and green store
//! positive and negative mass in units of the layer's density range. Blue
//! and alpha store the rounding residuals at 32 times that scale so short
//! edges can contribute less than a byte step.

use std::f64::consts::TAU;

use mln_engine::draw::{DrawRange, IndexBuffer, Resources, VertexBuffer};
use mln_engine::layer::binders::LayerBinders;
use mln_engine::layer::{GeometryVec, Upload};
use mln_engine::tile::geometry_tile_data::{clip_polygon_to_tile, limit_holes};
use mln_style::bitmap::PremultipliedImage;
use mln_style::constants::EXTENT;
use mln_style::feature::{GeometryCollection, GeometryCoordinate, classify_rings, signed_area};
use mln_style::size::Size;

use super::bucket::HeatmapBinders;
use crate::layers::clip_lines::clip_to_box;
use crate::layers::subdivision::{subdivide_polygon_grid, subdivide_vertex_line};
use crate::layers::tessellator::Tessellator;

/// The meshes share a program. Each instance supplies one triangle,
/// segment or blob and one set of paint attributes, regardless of strip size.
#[derive(Clone, Copy, mln_wire::Wire)]
pub(crate) enum Shape {
    Fill,
    Boundary,
    /// A polygon as one oriented rectangle: `a` is its centroid, `b` its
    /// half sides in quarter tile units, and `c` its major axis scaled to
    /// `i16::MAX`.
    Blob,
    Line,
}

/// A line's segment from `a` to `b`, which `c` repeats.
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct LineInstance {
    a: [i16; 2],
    b: [i16; 2],
    c: [i16; 2],
}

mln_engine::vertex_attributes!(LineInstance {
    a => "start_pos": Short2,
    b => "end_pos": Short2,
    c => "third_pos": Short2,
});

/// A polygon's fill triangle, boundary edge or blob, and the polygon's
/// size, by which the shader draws either its blob or its fill and
/// boundary.
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct PolygonInstance {
    a: [i16; 2],
    b: [i16; 2],
    c: [i16; 2],
    /// X is the polygon's farthest vertex from its centroid, in tile units,
    /// or `i16::MAX` for a polygon without a blob: the shader draws the
    /// blob when that is within 1.5 sigma. There a rectangle draws exactly,
    /// an L-shaped polygon within 1.2% of its density and a triangle within
    /// 0.6%. Y is, for a blob, the polygon's area over the rectangle's, in
    /// units of 1/16384.
    size: [i16; 2],
}

mln_engine::vertex_attributes!(PolygonInstance {
    a => "start_pos": Short2,
    b => "end_pos": Short2,
    c => "third_pos": Short2,
    size => "size": Short2,
});

const NO_BLOB: [i16; 2] = [i16::MAX, 0];

impl PolygonInstance {
    fn new([a, b, c]: [GeometryCoordinate; 3], size: [i16; 2]) -> Self {
        Self { a: [a.x, a.y], b: [b.x, b.y], c: [c.x, c.y], size }
    }
}

/// The blob of `polygon`'s rings, or `None` for a polygon too large or
/// thin for one.
fn blob(polygon: &GeometryCollection) -> Option<PolygonInstance> {
    let origin = polygon.first()?.first()?;
    let (ox, oy) = (f64::from(origin.x), f64::from(origin.y));
    // Twice the signed area, and the first and second moments times 6 and 12.
    let (mut area, mut sx, mut sy, mut sxx, mut syy, mut sxy) = (0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    for ring in polygon.iter() {
        for (p, q) in ring.iter().zip(ring.iter().cycle().skip(1)) {
            let (x0, y0) = (f64::from(p.x) - ox, f64::from(p.y) - oy);
            let (x1, y1) = (f64::from(q.x) - ox, f64::from(q.y) - oy);
            let cross = x0 * y1 - x1 * y0;
            area += cross;
            sx += (x0 + x1) * cross;
            sy += (y0 + y1) * cross;
            sxx += (x0 * x0 + x0 * x1 + x1 * x1) * cross;
            syy += (y0 * y0 + y0 * y1 + y1 * y1) * cross;
            sxy += (x0 * y1 + 2.0 * x0 * y0 + 2.0 * x1 * y1 + x1 * y0) * cross;
        }
    }
    if area == 0.0 {
        return None;
    }
    let (cx, cy) = (sx / (3.0 * area), sy / (3.0 * area));
    let xx = sxx / (6.0 * area) - cx * cx;
    let yy = syy / (6.0 * area) - cy * cy;
    let xy = sxy / (12.0 * area) - cx * cy;
    let mean = f64::midpoint(xx, yy);
    let spread = (0.25 * (xx - yy) * (xx - yy) + xy * xy).sqrt();
    // A rectangle 2a by 2b has variances a²/3 and b²/3 along its sides.
    let (a, b) = ((3.0 * (mean + spread)).sqrt(), (3.0 * (mean - spread).max(0.0)).sqrt());
    let mass = 0.5 * area.abs() / (4.0 * a * b);
    let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
    let reach = polygon
        .iter()
        .flatten()
        .map(|p| (f64::from(p.x) - ox - cx).hypot(f64::from(p.y) - oy - cy))
        .fold(0.0, f64::max)
        .ceil();
    let fits = |v: f64| v.is_finite() && v.abs() < f64::from(i16::MAX);
    if !(fits(4.0 * a) && fits(4.0 * b) && fits(reach) && fits(16384.0 * mass)) {
        return None;
    }
    Some(PolygonInstance {
        a: [(cx + ox).round() as i16, (cy + oy).round() as i16],
        b: [(4.0 * a).round() as i16, (4.0 * b).round() as i16],
        c: [(angle.cos() * 32767.0).round() as i16, (angle.sin() * 32767.0).round() as i16],
        size: [reach as i16, (16384.0 * mass).round() as i16],
    })
}

#[derive(Clone, mln_wire::Wire)]
pub(crate) struct ShapeBucket {
    pub(crate) shape: Shape,
    /// A line's instances; empty for a polygon's shapes.
    pub(crate) lines: GeometryVec<LineInstance>,
    /// A polygon's fills, boundary edges or blobs; empty for a line.
    pub(crate) polygons: GeometryVec<PolygonInstance>,
    pub(crate) binders: LayerBinders<HeatmapBinders>,
    #[wire(skip)]
    pub(crate) positions: Vec<[i16; 2]>,
}

impl ShapeBucket {
    pub(crate) fn new(shape: Shape, binders: LayerBinders<HeatmapBinders>) -> Self {
        Self { shape, binders, lines: GeometryVec::default(), polygons: GeometryVec::default(), positions: Vec::new() }
    }

    pub(crate) fn len(&self) -> usize {
        self.lines.len() + self.polygons.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub(crate) fn upload(&mut self, up: &mut Upload<'_>) {
        if matches!(self.shape, Shape::Line) {
            if up.caps().is_some() && !self.lines.is_moved() {
                self.positions = self.lines.data().iter().flat_map(|v| [v.a, v.b, v.c]).collect();
            }
            up.vec(&mut self.lines);
        } else {
            if up.caps().is_some() && !self.polygons.is_moved() {
                let blob = matches!(self.shape, Shape::Blob);
                self.positions =
                    self.polygons.data().iter().flat_map(|v| if blob { [v.a; 3] } else { [v.a, v.b, v.c] }).collect();
            }
            up.vec(&mut self.polygons);
        }
        super::bucket::upload_paint(up, &mut self.binders);
    }

    pub(crate) fn add_lines(&mut self, geometry: &GeometryCollection, close: bool, granularity: u32, clip: bool) {
        for line in geometry.iter() {
            // Close the original ring before clipping. Closing a clipped
            // ring would draw a hot line down every tile boundary.
            let subdivided;
            let line = if granularity >= 2 || (close && line.first() != line.last()) {
                subdivided = subdivide_vertex_line(line, granularity, close);
                &subdivided
            } else {
                line
            };
            for pair in line.windows(2) {
                let segment = [pair[0], pair[1]];
                let [a, b] = if clip {
                    let Some(clipped) = clip_to_box(segment, 0, 0, EXTENT as i16, EXTENT as i16) else { continue };
                    clipped
                } else {
                    segment
                };
                self.segment([a, b]);
            }
        }
    }

    pub(crate) fn add_polygons(
        &mut self,
        edges: &mut Self,
        blobs: &mut Self,
        geometry: &GeometryCollection,
        granularity: u32,
        clip: bool,
        terrain: bool,
    ) {
        Tessellator::with_shared(|t| {
            for polygon in classify_rings(geometry) {
                if clip
                    && polygon
                        .iter()
                        .flatten()
                        .any(|p| !(0..=EXTENT as i16).contains(&p.x) || !(0..=EXTENT as i16).contains(&p.y))
                {
                    for part in classify_rings(&clip_polygon_to_tile(&polygon)) {
                        self.polygon(edges, blobs, part, granularity, terrain, t);
                    }
                } else {
                    self.polygon(edges, blobs, polygon, granularity, terrain, t);
                }
            }
        });
    }

    pub(super) fn triangle(&mut self, edges: &mut Self, mut points: [GeometryCoordinate; 3]) {
        let winding = signed_area(&points);
        if winding == 0.0 {
            return;
        }
        if winding < 0.0 {
            points.swap(0, 1);
        }
        self.polygons.get_mut().push(PolygonInstance::new(points, NO_BLOB));
        let [a, b, c] = points;
        edges
            .polygons
            .get_mut()
            .extend([[a, b, c], [b, c, a], [c, a, b]].map(|edge| PolygonInstance::new(edge, NO_BLOB)));
    }

    pub(super) fn segment(&mut self, [a, b]: [GeometryCoordinate; 2]) {
        if a != b {
            self.lines.get_mut().push(LineInstance { a: [a.x, a.y], b: [b.x, b.y], c: [b.x, b.y] });
        }
    }

    fn polygon(
        &mut self,
        edges: &mut Self,
        blobs: &mut Self,
        mut polygon: GeometryCollection,
        granularity: u32,
        terrain: bool,
        t: &mut Tessellator,
    ) {
        let Some(outer) = polygon.first() else { return };
        let area = signed_area(outer);
        if area == 0.0 {
            return;
        }
        limit_holes(&mut polygon, 500);
        if terrain {
            // A ridge can fold the projected surface back onto itself.
            // The triangles then overlap and both add heat. Keep the
            // shared edges too: their tails cancel wherever the triangles
            // face the same way, and smooth the fold where they don't.
            let mesh = subdivide_polygon_grid(&polygon, granularity, false, t);
            for triangle in mesh.triangles {
                self.triangle(edges, triangle.map(|i| mesh.vertices[i as usize]));
            }
            return;
        }
        let size = match blob(&polygon) {
            Some(instance) => {
                blobs.polygons.get_mut().push(instance);
                instance.size
            }
            None => NO_BLOB,
        };
        let mut boundary = |a, b| {
            if a != b {
                let (a, b) = if area > 0.0 { (a, b) } else { (b, a) };
                edges.polygons.get_mut().push(PolygonInstance::new([a, b, b], size));
            }
        };
        let mut fill = |points: &[GeometryCoordinate], triangles: &[[u32; 3]]| {
            self.polygons
                .get_mut()
                .extend(triangles.iter().map(|tri| PolygonInstance::new(tri.map(|i| points[i as usize]), size)));
        };
        if granularity >= 2 {
            let mesh = subdivide_polygon_grid(&polygon, granularity, true, t);
            fill(&mesh.vertices, &mesh.triangles);
            for [i, j] in mesh.lines {
                boundary(mesh.vertices[i as usize], mesh.vertices[j as usize]);
            }
        } else {
            let points: Vec<_> = polygon.iter().flatten().copied().collect();
            fill(&points, t.triangulate(&polygon));
            for ring in polygon.iter() {
                for (&a, &b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
                    boundary(a, b);
                }
            }
        }
    }
}

#[repr(transparent)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Corner {
    corner: [i16; 2],
}
mln_engine::vertex_attributes!(Corner { corner => "corner": Short2 });

/// X selects the start (−), end (+) or third vertex (0). A fill has
/// Y = 0. Boundary strips use ±1 at the edge and ±2 at the strip's reach,
/// at most four sigma, which the vertex shader shortens where the edge's
/// tail stays below what a point kernel leaves out, and narrows at the
/// ends to the reaches' ellipse around each endpoint. They share the fill's
/// endpoints so the rasterizer chooses the side even when the sample is
/// exactly on an edge.
#[rustfmt::skip]
const POLYGON: [[i16;2];15] = [
    [-1,0], [1,0], [0,0],
    [-2,-1], [-1,-1], [1,-1], [2,-1], [-2,-2], [2,-2],
    [-2, 1], [-1, 1], [1, 1], [2, 1], [-2, 2], [2, 2],
];
#[rustfmt::skip]
const POLYGON_INDEXES: [u16;27] = [
    0, 1, 2,
    3, 4, 7,  4, 5, 7,   5, 8, 7,   5, 6, 8,
    9,10,13, 10,11,13,  11,14,13,  11,12,14,
];

/// The line grid steps by half the strip's reach (Y = 3..7) across the
/// strip and past each endpoint. The source line is already subdivided lengthwise.
/// Small kernels use only the four outer corners.
const LINE_COLUMNS: [i16; 6] = [-3, -2, -1, 1, 2, 3];
const LINE_ROWS: [i16; 5] = [3, 4, 5, 6, 7];

/// A blob's quad: X is ±1 along its major axis, Y − 9 is ±1 across it.
const BLOB: [[i16; 2]; 4] = [[-1, 8], [1, 8], [1, 10], [-1, 10]];

pub(crate) struct ShapeTemplate {
    pub(crate) vertices: VertexBuffer,
    pub(crate) indexes: IndexBuffer,
}

impl ShapeTemplate {
    pub(crate) const VERTEX_COUNT: usize = POLYGON.len() + LINE_COLUMNS.len() * LINE_ROWS.len() + BLOB.len();

    pub(crate) fn new(res: &mut Resources<'_>) -> Self {
        let mut vertices: Vec<_> = POLYGON.map(|corner| Corner { corner }).into();
        for y in LINE_ROWS {
            vertices.extend(LINE_COLUMNS.map(|x| Corner { corner: [x, y] }));
        }
        let mut indexes = POLYGON_INDEXES.to_vec();
        let cols = LINE_COLUMNS.len() as u16;
        let rows = LINE_ROWS.len() as u16;
        let mut quad = |x, y, width, height| {
            let a = POLYGON.len() as u16 + y * cols + x;
            let b = a + height * cols;
            indexes.extend([a, a + width, b + width, a, b + width, b]);
        };
        quad(0, 0, cols - 1, rows - 1);
        for y in 0..rows - 1 {
            for x in 0..cols - 1 {
                quad(x, y, 1, 1);
            }
        }
        let blob = vertices.len() as u16;
        vertices.extend(BLOB.map(|corner| Corner { corner }));
        indexes.extend([0, 1, 2, 0, 2, 3].map(|i| blob + i));
        Self { vertices: res.vertices(&vertices), indexes: res.indexes(&indexes) }
    }

    pub(crate) fn ranges(bucket: &ShapeBucket) -> Vec<DrawRange> {
        let range = |first_index, index_count| DrawRange {
            first_index,
            index_count,
            base_vertex: 0,
            first_instance: 0,
            instance_count: bucket.len() as u32,
        };
        match bucket.shape {
            Shape::Fill => vec![range(0, 3)],
            Shape::Boundary => vec![range(3, 24)],
            Shape::Blob => {
                let cells = (LINE_COLUMNS.len() - 1) * (LINE_ROWS.len() - 1);
                vec![range((POLYGON_INDEXES.len() + 6 + 6 * cells) as u32, 6)]
            }
            Shape::Line => {
                let first = POLYGON_INDEXES.len() as u32;
                let cells = (LINE_COLUMNS.len() - 1) * (LINE_ROWS.len() - 1);
                vec![range(first, 6), range(first + 6, 6 * cells as u32)]
            }
        }
    }
}

/// Owen's T for an endpoint at tangential distance t and perpendicular
/// distance h. Columns sample u = t / (h + t), so the shader needs no atan.
/// Rows cover h in [0, 4] standard deviations. T is in [0, 1/4]. Store it
/// in two channels so linear filtering preserves small differences between
/// the two endpoints of a short edge. An RG sample decodes as
/// (256 R + G) / 1028, since 4 × 65535 / 255 = 1028.
///
/// The last column also gives the normal integral needed for lines:
/// for t ≥ 0, Φ(t) − 1/2 = 1/2 − 2 T(t, ∞).
pub(crate) fn integral_table() -> PremultipliedImage {
    const SIDE: usize = 129;
    const STEP: f64 = 1.0 / (SIDE - 1) as f64;
    let mut image = PremultipliedImage::new(Size::new(SIDE as u32, SIDE as u32));
    let angles: [f64; SIDE] = std::array::from_fn(|i| {
        let u = i as f64 * STEP;
        u.atan2(1.0 - u)
    });
    let intervals: [_; SIDE - 1] = std::array::from_fn(|i| {
        let (start, end) = (angles[i], angles[i + 1]);
        let scale = f64::midpoint(start, end).cos().recip();
        ((end - start) / TAU, -0.5 * scale * scale)
    });
    for (row, pixels) in image.data.as_chunks_mut::<{ 4 * SIDE }>().0.iter_mut().enumerate() {
        let h = 4.0 * row as f64 * STEP;
        let mut mass = 0.0;
        pixels[..4].copy_from_slice(&[0, 0, 0, 255]);
        for (pixel, (width, exponent)) in pixels[4..].as_chunks_mut::<4>().0.iter_mut().zip(&intervals) {
            mass += (h * h * exponent).exp() * width;
            let [hi, lo] = ((mass * 4.0 * 65535.0).round() as u16).to_be_bytes();
            *pixel = [hi, lo, 0, 255];
        }
    }
    image
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::blob;
    use crate::layers::test_support::{collection, square};

    #[rstest]
    #[case::wide(square(100, 200, 300, 260), [200, 230], [400, 120], [32767, 0], 105)]
    #[case::tall(square(0, 0, 20, 100), [10, 50], [200, 40], [0, 32767], 51)]
    fn blob_of_a_rectangle_is_the_rectangle(
        #[case] rectangle: mln_style::feature::GeometryCollection,
        #[case] center: [i16; 2],
        #[case] quarter_sides: [i16; 2],
        #[case] axis: [i16; 2],
        #[case] reach: i16,
    ) {
        let instance = blob(&rectangle).expect("a blob");
        assert_eq!(instance.a, center);
        assert_eq!(instance.b, quarter_sides);
        assert_eq!(instance.c, axis);
        assert_eq!(instance.size, [reach, 16384]);
    }

    #[test]
    fn polygon_without_area_has_no_blob() {
        assert!(blob(&collection(&[&[(0, 0), (10, 10), (20, 20)]])).is_none());
    }

    #[test]
    fn polygon_too_large_for_its_blob_has_none() {
        assert!(blob(&square(-10000, -10000, 10000, 10000)).is_none());
    }
}
