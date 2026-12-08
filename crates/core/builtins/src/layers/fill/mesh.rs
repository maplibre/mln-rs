//! Fill meshes: the triangles that fill polygons, and the lines that
//! outline them, over the same vertices.

use glam::DVec2;
use mln_engine::tile::geometry_tile_data::limit_holes;
use mln_style::constants::EXTENT;
use mln_style::feature::{GeometryCollection, classify_rings, signed_area};
use mln_style::geometry::Point;
use mln_style::tile_id::CanonicalTileID;

use crate::layers::fill::bucket::FillLayoutVertex;
use crate::layers::fill::corners::{FillArcVertex, Moving, RoundedPolygon, round_polygon};
use crate::layers::segments::{Indexed, VertexBuffer};
use crate::layers::subdivision::{
    TILE_BORDER_STRIP_WIDTH, add_tile_border_strips, subdivide_polygon, subdivide_triangles, subdivide_vertex_line,
};
use crate::layers::tessellator::Tessellator;

/// The buffers of a fill bucket that its polygons' meshes go in.
pub(crate) struct FillBuffers<'a> {
    pub(crate) vertices: &'a mut Vec<FillLayoutVertex>,
    /// Where the outline segment that starts at each vertex ends, the
    /// vertex itself where none does.
    pub(crate) outline_ends: &'a mut Vec<FillLayoutVertex>,
    pub(crate) triangles: Indexed<'a>,
    #[cfg(not(target_family = "wasm"))]
    pub(crate) lines: Indexed<'a>,
    #[cfg(target_family = "wasm")]
    pub(crate) has_outlines: &'a mut bool,
    /// Of a bucket whose fills round their corners, how each vertex moves
    /// with the corner distance, and each outline end.
    pub(crate) arcs: Option<ArcBuffers<'a>>,
}

/// The arcs of a bucket's vertices and outline ends
/// ([`FillBuffers::arcs`]), one for each.
pub(crate) struct ArcBuffers<'a> {
    pub(crate) vertices: &'a mut Vec<FillArcVertex>,
    pub(crate) outline_ends: &'a mut Vec<FillArcVertex>,
}

/// A bucket's vertices and their arcs, which [`Indexed`] copies together.
struct WithArcs<'a> {
    vertices: &'a mut Vec<FillLayoutVertex>,
    arcs: &'a mut Vec<FillArcVertex>,
}

impl VertexBuffer for WithArcs<'_> {
    fn len(&self) -> usize {
        self.vertices.len()
    }

    fn push_copy(&mut self, source: usize) {
        self.vertices.push(self.vertices[source]);
        self.arcs.push(self.arcs[source]);
    }
}

impl FillBuffers<'_> {
    /// Adds the meshes of the polygons of `geometry`, a tile's rings. A
    /// `granularity` of 2 or more subdivides them on a grid of that many
    /// cells per axis, for the globe. Otherwise a geometry that carries
    /// triangles, as MLT tiles' do, is filled with them unless they point
    /// past its vertices or the bucket rounds corners.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn add_polygons(
        &mut self,
        geometry: &GeometryCollection,
        canonical: &CanonicalTileID,
        granularity: u32,
        tessellator: &mut Tessellator,
    ) {
        if granularity < 2 && self.arcs.is_none() && self.add_carried_triangles(geometry) {
            return;
        }
        for mut polygon in classify_rings(geometry) {
            // Bounds earcut's work on polygons with very many holes.
            limit_holes(&mut polygon, 500);
            if self.arcs.is_some()
                && let Some(rounded) = round_polygon(&polygon)
            {
                self.add_rounded(&rounded, canonical, granularity, tessellator);
                continue;
            }
            let first = self.vertices.len();
            if granularity >= 2 {
                let mut mesh = subdivide_polygon(&polygon, canonical, granularity, true, tessellator);
                add_tile_border_strips(&mut mesh, canonical, TILE_BORDER_STRIP_WIDTH);
                if mesh.triangles.is_empty() && mesh.lines.is_empty() {
                    continue;
                }
                self.vertices.reserve(mesh.vertices.len());
                for &p in &mesh.vertices {
                    self.vertices.push(FillLayoutVertex::new(p));
                }
                self.triangles.add_slice(self.vertices, first, &mesh.triangles);
                #[cfg(not(target_family = "wasm"))]
                self.lines.add_slice(self.vertices, first, &mesh.lines);
                #[cfg(target_family = "wasm")]
                if !mesh.lines.is_empty() {
                    *self.has_outlines = true;
                }
                self.add_outline_ends(first, &mesh.lines);
            } else {
                self.add_rings(&polygon, tessellator.triangulate(&polygon), false);
            }
            self.extend_arcs();
        }
    }

    /// Gives the vertices and outline ends added since the arcs last were
    /// arcs that don't move, in a bucket that rounds corners.
    fn extend_arcs(&mut self) {
        if let Some(arcs) = &mut self.arcs {
            arcs.vertices.resize(self.vertices.len(), FillArcVertex::default());
            arcs.outline_ends.resize(self.outline_ends.len(), FillArcVertex::default());
        }
    }

    /// Adds the mesh of `rounded`, the polygon of the tile `canonical` with
    /// its corners rounded, subdivided as [`FillBuffers::add_polygons`]
    /// subdivides with `granularity`.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn add_rounded(
        &mut self,
        rounded: &RoundedPolygon,
        canonical: &CanonicalTileID,
        granularity: u32,
        tessellator: &mut Tessellator,
    ) {
        let mut core_rings = Vec::with_capacity(rounded.core.len());
        let mut core_vertices = Vec::new();
        for ring in &rounded.core {
            let mut pts = Vec::with_capacity(ring.len());
            for &i in ring {
                pts.push(point(rounded.vertices[i as usize].at_max()));
                core_vertices.push(i);
            }
            core_rings.push(pts);
        }
        let tri_slice = tessellator.triangulate(&core_rings);
        let mut triangles = Vec::with_capacity(tri_slice.len() + rounded.corners.len());
        for t in tri_slice {
            triangles.push([core_vertices[t[0] as usize], core_vertices[t[1] as usize], core_vertices[t[2] as usize]]);
        }
        triangles.extend_from_slice(&rounded.corners);

        let mut lines = Vec::new();
        let vertices: Vec<Moving> = if granularity < 2 {
            for outline in &rounded.outlines {
                for k in 0..outline.len() {
                    lines.push([outline[k], outline[(k + 1) % outline.len()]]);
                }
            }
            rounded.vertices.clone()
        } else {
            let (mut vertices, subdivided) = subdivide_rounded(rounded, &triangles, canonical, granularity);
            triangles = subdivided;
            add_subdivided_outlines(rounded, granularity, &mut vertices, &mut lines);
            if canonical.z == 0 {
                let mut write = 0;
                for read in 0..lines.len() {
                    let line = lines[read];
                    if (0.0..=f64::from(EXTENT)).contains(&vertices[line[0] as usize].at_max().x)
                        && (0.0..=f64::from(EXTENT)).contains(&vertices[line[1] as usize].at_max().x)
                    {
                        lines[write] = line;
                        write += 1;
                    }
                }
                lines.truncate(write);
            }
            vertices
        };
        if triangles.is_empty() && lines.is_empty() {
            return;
        }

        self.extend_arcs();
        let Some(arcs) = &mut self.arcs else {
            return;
        };
        let first = self.vertices.len();
        for vertex in &vertices {
            let (pos, arc) = vertex.vertex();
            self.vertices.push(pos);
            arcs.vertices.push(arc);
        }
        let mut buffer = WithArcs { vertices: self.vertices, arcs: arcs.vertices };
        self.triangles.add_slice(&mut buffer, first, &triangles);
        #[cfg(not(target_family = "wasm"))]
        self.lines.add_slice(&mut buffer, first, &lines);
        #[cfg(target_family = "wasm")]
        if !lines.is_empty() {
            *self.has_outlines = true;
        }
        self.add_outline_ends(first, &lines);
    }

    /// Adds the mesh of `geometry` with the triangles it carries, over all
    /// its rings, and the outline of each ring with an area, unless the
    /// triangles point past its vertices. Returns whether it did.
    fn add_carried_triangles(&mut self, geometry: &GeometryCollection) -> bool {
        let (triangles, []) = geometry.triangles().as_chunks::<3>() else {
            return false;
        };
        if triangles.is_empty() {
            return false;
        }
        let mut vertex_count = 0usize;
        for ring in geometry.iter() {
            vertex_count += ring.len();
        }
        for tri in triangles {
            for &i in tri {
                if i as usize >= vertex_count {
                    return false;
                }
            }
        }
        // The rings that earcut would outline: classify_rings drops those
        // without an area, unless there is only one.
        self.add_rings(geometry, triangles, geometry.len() > 1);
        true
    }

    /// Adds the mesh of `rings`, filled with `triangles` and outlined
    /// around each ring (skipping zero-area rings when `check_area` is set).
    #[inline(never)]
    fn add_rings(&mut self, rings: &[Vec<Point<i16>>], triangles: &[[u32; 3]], check_area: bool) {
        let first = self.vertices.len();
        #[cfg(not(target_family = "wasm"))]
        let mut ring_lines: Vec<[u32; 2]> = Vec::new();
        #[cfg(not(target_family = "wasm"))]
        let mut ring_start = 0u32;
        for ring in rings {
            self.vertices.reserve(ring.len());
            for &p in ring {
                self.vertices.push(FillLayoutVertex::new(p));
            }
            #[cfg(not(target_family = "wasm"))]
            {
                let ring_end = ring_start + ring.len() as u32;
                if (!check_area || signed_area(ring) != 0.0) && ring_end > ring_start {
                    for i in ring_start..ring_end - 1 {
                        ring_lines.push([i, i + 1]);
                    }
                    if ring.first() != ring.last() {
                        ring_lines.push([ring_end - 1, ring_start]);
                    }
                }
                ring_start = ring_end;
            }
        }
        self.triangles.add_slice(self.vertices, first, triangles);
        #[cfg(not(target_family = "wasm"))]
        self.lines.add_slice(self.vertices, first, &ring_lines);

        // Each vertex of an outlined ring ends at the next, and its last at
        // its first. The copies that drawing the mesh made end where they
        // start.
        let mut start = first;
        for ring in rings {
            let end = start + ring.len();
            if (!check_area || signed_area(ring) != 0.0) && end > start {
                self.outline_ends.extend_from_slice(&self.vertices[start + 1..end]);
                self.outline_ends.push(self.vertices[start]);
                #[cfg(target_family = "wasm")]
                if end - start > 1 || ring.first() != ring.last() {
                    *self.has_outlines = true;
                }
            } else {
                self.outline_ends.extend_from_slice(&self.vertices[start..end]);
            }
            start = end;
        }
        let copies = self.outline_ends.len();
        self.outline_ends.extend_from_slice(&self.vertices[copies..]);
    }

    /// Adds the outline ends of the vertices that adding a mesh from
    /// `first` added, from the mesh's `lines`. The copies that drawing the
    /// mesh made end where they start, and a vertex that starts a second
    /// line, as one where two rings touch does, gets a copy to start it
    /// from.
    ///
    /// Of a bucket that rounds corners, the arcs of the outline ends follow
    /// their vertices', and a vertex is the same as another only with the
    /// same arc.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn add_outline_ends(&mut self, first: usize, lines: &[[u32; 2]]) {
        let start = self.outline_ends.len();
        self.outline_ends.extend_from_slice(&self.vertices[start..]);
        if let Some(arcs) = &mut self.arcs {
            arcs.vertices.resize(self.vertices.len(), FillArcVertex::default());
            arcs.outline_ends.extend_from_slice(&arcs.vertices[start..]);
        }
        let arc = |arcs: &Option<ArcBuffers<'_>>, i: usize| arcs.as_ref().map(|arcs| arcs.vertices[i]);
        let end_arc = |arcs: &Option<ArcBuffers<'_>>, i: usize| arcs.as_ref().map(|arcs| arcs.outline_ends[i]);
        for &[from, to] in lines {
            let (from, to) = (first + from as usize, first + to as usize);
            let end = (self.vertices[to], arc(&self.arcs, to));
            if (self.vertices[from], arc(&self.arcs, from)) == end {
                continue;
            }
            if (self.outline_ends[from], end_arc(&self.arcs, from)) == (self.vertices[from], arc(&self.arcs, from)) {
                self.outline_ends[from] = end.0;
                if let Some(arcs) = &mut self.arcs {
                    arcs.outline_ends[from] = arcs.vertices[to];
                }
            } else {
                self.vertices.push(self.vertices[from]);
                self.outline_ends.push(end.0);
                if let Some(arcs) = &mut self.arcs {
                    arcs.vertices.push(arcs.vertices[from]);
                    arcs.outline_ends.push(arcs.vertices[to]);
                }
            }
        }
    }
}

/// `p` as a point for earcut.
fn point(p: DVec2) -> Point<f64> {
    Point::new(p.x, p.y)
}

/// The vertices and `triangles` of `rounded`, triangulated with its
/// vertices at their corners' greatest distances, subdivided on the tile
/// `canonical`'s grid of `granularity` cells per axis, with tile border
/// strips.
///
/// A vertex that subdivision adds moves with the triangle it lies in,
/// interpolated from its vertices, which move with one corner or not at
/// all: each piece of a triangle moves as the triangle does, and so stays
/// inside it at every distance.
#[cfg_attr(target_arch = "wasm32", inline(never))]
fn subdivide_rounded(
    rounded: &RoundedPolygon,
    triangles: &[[u32; 3]],
    canonical: &CanonicalTileID,
    granularity: u32,
) -> (Vec<Moving>, Vec<[u32; 3]>) {
    let mut points = Vec::with_capacity(rounded.vertices.len());
    for v in &rounded.vertices {
        points.push(tile_point(v.at_max()));
    }
    let (mut mesh, sources) = subdivide_triangles(&points, triangles, canonical, granularity);
    let position = |p: Point<i16>| DVec2::new(f64::from(p.x), f64::from(p.y));
    let mut vertices = Vec::with_capacity(mesh.vertices.len());
    for (i, (&p, &source)) in mesh.vertices.iter().zip(&sources).enumerate() {
        // The polygon's own vertices come first, each its own.
        let vertex = if let Some(&vertex) = rounded.vertices.get(i) {
            vertex
        } else {
            let p = position(p);
            triangles
                .get(source as usize)
                .and_then(|triangle| {
                    let corners = triangle.map(|i| position(points[i as usize]));
                    let weights = weights(p, corners)?;
                    let verts = triangle.map(|i| &rounded.vertices[i as usize]);
                    Moving::mix(&[(weights[0], verts[0]), (weights[1], verts[1]), (weights[2], verts[2])])
                })
                .unwrap_or_else(|| Moving::fixed(p))
        };
        vertices.push(vertex);
    }
    add_tile_border_strips(&mut mesh, canonical, TILE_BORDER_STRIP_WIDTH);
    for &p in &mesh.vertices[vertices.len()..] {
        vertices.push(Moving::fixed(position(p)));
    }
    (vertices, mesh.triangles)
}

/// The weights of the `corners` of a triangle that sum to `p`, or `None`
/// for a triangle without an area. Subdivision rounds the vertices it adds
/// to whole units, so `p` takes the weights of the nearest point on an edge
/// that it lies within a unit of: the triangles of an arc can be thin
/// enough that the rounding would otherwise throw their weights far off.
fn weights(p: DVec2, corners: [DVec2; 3]) -> Option<[f64; 3]> {
    const ON_EDGE: f64 = 1.0;

    let area = (corners[1] - corners[0]).perp_dot(corners[2] - corners[0]);
    if area == 0.0 {
        return None;
    }
    let mut best: Option<(f64, usize, f64)> = None;
    for k in 0..3 {
        let (a, b) = (corners[(k + 1) % 3], corners[(k + 2) % 3]);
        let edge = b - a;
        let length_squared = edge.length_squared();
        if length_squared > 0.0 {
            let t = ((p - a).dot(edge) / length_squared).clamp(0.0, 1.0);
            let dist = (a + edge * t - p).length();
            if dist < ON_EDGE && best.is_none_or(|b| dist < b.0) {
                best = Some((dist, k, t));
            }
        }
    }
    if let Some((_, k, t)) = best {
        let mut weights = [0.0; 3];
        weights[(k + 1) % 3] = 1.0 - t;
        weights[(k + 2) % 3] = t;
        return Some(weights);
    }
    let mut weights = [0.0; 3];
    let mut sum = 0.0;
    for k in 0..3 {
        let w = ((corners[(k + 2) % 3] - corners[(k + 1) % 3]).perp_dot(p - corners[(k + 1) % 3]) / area).max(0.0);
        weights[k] = w;
        sum += w;
    }
    (sum > 0.0).then(|| [weights[0] / sum, weights[1] / sum, weights[2] / sum])
}

/// Appends to `vertices` the outlines of `rounded`, subdivided on a grid of
/// `granularity` cells per axis, and to `lines` the lines between them. A
/// vertex that subdivision adds moves with the ends of its line.
fn add_subdivided_outlines(
    rounded: &RoundedPolygon,
    granularity: u32,
    vertices: &mut Vec<Moving>,
    lines: &mut Vec<[u32; 2]>,
) {
    for outline in &rounded.outlines {
        let ring_first = vertices.len() as u32;
        let n = outline.len();
        for k in 0..n {
            let (from, to) = (outline[k], outline[(k + 1) % n]);
            let (a, b) = (&rounded.vertices[from as usize], &rounded.vertices[to as usize]);
            vertices.push(*a);
            let (pa, pb) = (a.at_max(), b.at_max());
            let edge = pb - pa;
            let crossings = subdivide_vertex_line(&[tile_point(pa), tile_point(pb)], granularity, false);
            if crossings.len() > 2 {
                for p in &crossings[1..crossings.len() - 1] {
                    let p = DVec2::new(f64::from(p.x), f64::from(p.y));
                    let t = ((p - pa).dot(edge) / edge.length_squared()).clamp(0.0, 1.0);
                    vertices.push(Moving::mix(&[(1.0 - t, a), (t, b)]).unwrap_or_else(|| Moving::fixed(p)));
                }
            }
        }
        let ring_end = vertices.len() as u32;
        if ring_end > ring_first {
            for i in ring_first..ring_end {
                lines.push([i, if i + 1 == ring_end { ring_first } else { i + 1 }]);
            }
        }
    }
}

/// `p` rounded to a tile coordinate.
fn tile_point(p: DVec2) -> Point<i16> {
    Point::new(p.x.round() as i16, p.y.round() as i16)
}

#[cfg(test)]
#[path = "mesh_test.rs"]
mod tests;
