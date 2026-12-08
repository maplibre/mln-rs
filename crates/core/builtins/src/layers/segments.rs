//! The built-in layers' index buffers, drawn in segments: a segment's
//! 16-bit indices address at most [`MAX_SEGMENT_VERTICES`] vertices from
//! its first.

use mln_engine::draw::ground::point_center;
use mln_engine::draw::{DrawRange, Mesh, Resources, Textures, VertexBinding};
use mln_engine::layer::{BucketGeometry, GeometryVec, Upload, Wire, bucket_indexes, bucket_vertices};
use mln_gfx::ColorMode;
use mln_gfx::gpu::ShaderKey;
use mln_style::constants::EXTENT;
use mln_style::feature::GeometryCollection;

use crate::layers::triangle_mesh;

/// A range of a mesh's vertices and indexes that one draw call draws,
/// within the 16-bit indexes of one segment, and its instances.
#[derive(Clone, Debug, PartialEq, Wire)]
pub(crate) struct SegmentBase {
    pub(crate) vertex_offset: usize,
    pub(crate) index_offset: usize,
    pub(crate) vertex_length: usize,
    pub(crate) index_length: usize,
    pub(crate) base_instance: usize,
    pub(crate) instance_count: usize,
    pub(crate) sort_key: f32,
}

impl SegmentBase {
    /// An empty segment from the vertex at `vertex_offset` and the index at
    /// `index_offset`.
    #[must_use]
    pub(crate) fn new(vertex_offset: usize, index_offset: usize) -> Self {
        Self::with_lengths(vertex_offset, index_offset, 0, 0)
    }

    /// The segment of `vertex_length` vertices and `index_length` indexes from
    /// those offsets.
    #[must_use]
    pub(crate) fn with_lengths(
        vertex_offset: usize,
        index_offset: usize,
        vertex_length: usize,
        index_length: usize,
    ) -> Self {
        SegmentBase {
            vertex_offset,
            index_offset,
            vertex_length,
            index_length,
            base_instance: 0,
            instance_count: 1,
            sort_key: 0.0,
        }
    }

    /// The draw call that draws the segment.
    #[must_use]
    pub(crate) fn range(&self) -> DrawRange {
        DrawRange {
            first_index: self.index_offset as u32,
            index_count: self.index_length as u32,
            base_vertex: self.vertex_offset as i32,
            first_instance: self.base_instance as u32,
            instance_count: self.instance_count as u32,
        }
    }
}

/// Converts a slice of segments into draw ranges without monomorphizing an
/// iterator chain at every layer.
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[must_use]
pub(crate) fn segment_ranges(segments: &[SegmentBase]) -> Vec<DrawRange> {
    let mut out = Vec::with_capacity(segments.len());
    for segment in segments {
        out.push(segment.range());
    }
    out
}

/// The most vertices a segment holds, since they are addressed by 16-bit
/// indices.
pub(crate) const MAX_SEGMENT_VERTICES: usize = u16::MAX as usize;

/// A position-only layout vertex shared by circle and heatmap buckets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, bytemuck::Pod, bytemuck::Zeroable)]
#[repr(C)]
pub(crate) struct PosVertex {
    pub(crate) a1: [i16; 2],
}

mln_engine::vertex_attributes!(PosVertex { a1 => "pos": Short2 });

/// Adds the quads that circles and heatmap points are drawn as, one for
/// each point of `geometry` (filtering to `0..EXTENT` when `clip_to_tile`
/// is true), and indexes their triangles into segments of `sort_key`
/// ([`Indexed::add_slice_keyed`]). Each corner is the point doubled, with
/// the corner's right and top sides in the low bits.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn add_point_quads(
    vertices: &mut Vec<PosVertex>,
    triangles: &mut Indexed<'_>,
    sort_key: f32,
    geometry: &GeometryCollection,
    clip_to_tile: bool,
) {
    for ring in geometry.iter() {
        for &p in ring {
            if clip_to_tile && (!(0..EXTENT).contains(&i32::from(p.x)) || !(0..EXTENT).contains(&i32::from(p.y))) {
                continue;
            }
            let (x, y) = (p.x.wrapping_mul(2), p.y.wrapping_mul(2));
            let first = vertices.len();
            vertices.reserve(4);
            for a1 in [[x, y], [x | 1, y], [x | 1, y | 1], [x, y | 1]] {
                vertices.push(PosVertex { a1 });
            }
            triangles.add_slice_keyed(vertices, first, sort_key, &[[0, 1, 2], [0, 3, 2]]);
        }
    }
}

/// Shared upload of point-quad geometry (`vertices`, `centers`, `triangles`)
/// for circle and heatmap buckets.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn upload_point_geometry(
    vertices: &mut GeometryVec<PosVertex>,
    centers: &mut Vec<[i16; 2]>,
    triangles: &mut GeometryVec<u16>,
    up: &mut Upload<'_>,
) {
    if up.caps().is_some() && !vertices.is_moved() {
        let data = vertices.data();
        let mut out = Vec::with_capacity(data.len());
        for vertex in data.iter() {
            out.push(point_center(vertex.a1));
        }
        *centers = out;
    }
    up.vec(vertices);
    up.indexes(triangles);
}

/// Shared construction of a tile's single-quad point mesh for circle and
/// heatmap layers, or `None` when the bucket's geometry isn't uploaded.
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[expect(clippy::too_many_arguments, reason = "shared tile mesh builder for circle and heatmap")]
pub(crate) fn point_tile_draw(
    res: &mut Resources<'_>,
    geometry: &BucketGeometry,
    vertices: &GeometryVec<PosVertex>,
    triangles: &GeometryVec<u16>,
    segments: &[SegmentBase],
    shader: ShaderKey,
    color_mode: ColorMode,
    paint_binding: Option<VertexBinding>,
) -> Option<Mesh> {
    let (verts, indexes) = (bucket_vertices(geometry, vertices)?, bucket_indexes(geometry, triangles)?);
    let vertex_count = if segments.is_empty() { 0 } else { vertices.len() };
    let mut vertex_bindings = Vec::with_capacity(1 + usize::from(paint_binding.is_some()));
    vertex_bindings.push(VertexBinding::of::<PosVertex>(&verts));
    if let Some(binding) = paint_binding {
        vertex_bindings.push(binding);
    }
    let mesh = triangle_mesh(
        res,
        shader,
        color_mode,
        vertex_bindings,
        vertex_count,
        indexes,
        segment_ranges(segments),
        Textures::default(),
    );
    Some(mesh)
}

/// A vertex buffer that [`Indexed`] indexes, and copies vertices of when it
/// spreads a mesh over segments.
pub(crate) trait VertexBuffer {
    fn len(&self) -> usize;

    /// Appends a copy of the vertex at `source`.
    fn push_copy(&mut self, source: usize);
}

impl<V: Copy> VertexBuffer for Vec<V> {
    fn len(&self) -> usize {
        Vec::len(self)
    }

    fn push_copy(&mut self, source: usize) {
        self.push(self[source]);
    }
}

/// The indexes of one kind of primitive, such as triangles or lines, over a
/// vertex buffer, and the segments that draw them.
///
/// Where a vertex buffer has per-vertex buffers beside it, a mesh larger
/// than a segment, whose split copies vertices, must extend them after, or
/// be indexed through a [`VertexBuffer`] that copies them too.
pub(crate) struct Indexed<'a> {
    pub(crate) indexes: &'a mut Vec<u16>,
    pub(crate) segments: &'a mut Vec<SegmentBase>,
}

impl Indexed<'_> {
    /// Indexes `primitives`, each `N` indices into a mesh whose vertices are
    /// `vertices[first..]`, which follow every vertex the segments draw, and
    /// returns where the mesh's first vertex is in its segment: 0 for a mesh
    /// spread over several, whose first segment starts at it, and for a mesh
    /// without primitives, which no segment draws.
    ///
    /// A mesh that fits in a segment goes in the last one when that ends at
    /// `first` and has room, or else in a new one. A larger mesh is spread
    /// over several: the first draws the mesh's leading vertices in place,
    /// and each later one draws copies, appended to `vertices`, of the
    /// vertices its primitives use. A mesh without primitives adds no
    /// segment.
    #[cfg(test)]
    pub(crate) fn add<const N: usize>(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        primitives: impl IntoIterator<Item = [u32; N]>,
    ) -> usize {
        self.add_keyed(vertices, first, 0.0, primitives)
    }

    /// Indexes a contiguous slice of `N`-vertex `primitives`.
    pub(crate) fn add_slice<const N: usize>(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        primitives: &[[u32; N]],
    ) -> usize {
        self.add_flat_keyed(vertices, first, 0.0, N, primitives.as_flattened())
    }

    /// Indexes a contiguous slice of `u16` triangles without monomorphizing
    /// `add_keyed`.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(crate) fn add_u16_triangles(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        primitives: &[[u16; 3]],
    ) -> usize {
        let flat_u16 = primitives.as_flattened();
        if flat_u16.is_empty() {
            return 0;
        }
        let count = vertices.len() - first;
        if count > MAX_SEGMENT_VERTICES {
            let mut flat = Vec::with_capacity(flat_u16.len());
            for &i in flat_u16 {
                flat.push(u32::from(i));
            }
            self.add_split_flat(vertices, first, count, 0.0, 3, &flat);
            return 0;
        }
        let (base, index_offset) = self.prepare_segment(first, count, 0.0, flat_u16.len());
        let base_u16 = base as u16;
        for &i in flat_u16 {
            self.indexes.push(base_u16 + i);
        }
        self.finish_segment(count, index_offset);
        base
    }

    /// [`Indexed::add_slice`] into segments of one sort key.
    pub(crate) fn add_slice_keyed<const N: usize>(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        sort_key: f32,
        primitives: &[[u32; N]],
    ) -> usize {
        self.add_flat_keyed(vertices, first, sort_key, N, primitives.as_flattened())
    }

    /// Non-generic core for slice-backed primitives.
    #[inline(never)]
    fn add_flat_keyed(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        sort_key: f32,
        stride: usize,
        flat: &[u32],
    ) -> usize {
        if flat.is_empty() {
            return 0;
        }
        let count = vertices.len() - first;
        if count > MAX_SEGMENT_VERTICES {
            self.add_split_flat(vertices, first, count, sort_key, stride, flat);
            return 0;
        }
        let (base, index_offset) = self.prepare_segment(first, count, sort_key, flat.len());
        let base_u32 = base as u32;
        for &i in flat {
            self.indexes.push((base_u32 + i) as u16);
        }
        self.finish_segment(count, index_offset);
        base
    }

    /// [`Indexed::add`] into segments of one sort key, which a draw orders
    /// by: a mesh continues the last segment only if it has `sort_key`.
    #[cfg(test)]
    pub(crate) fn add_keyed<const N: usize>(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        sort_key: f32,
        primitives: impl IntoIterator<Item = [u32; N]>,
    ) -> usize {
        let mut primitives = primitives.into_iter();
        let Some(first_primitive) = primitives.next() else {
            return 0;
        };
        let count = vertices.len() - first;
        if count > MAX_SEGMENT_VERTICES {
            let mut flat = Vec::with_capacity(N * (1 + primitives.size_hint().0));
            flat.extend_from_slice(&first_primitive);
            for primitive in primitives {
                flat.extend_from_slice(&primitive);
            }
            self.add_split_flat(vertices, first, count, sort_key, N, &flat);
            return 0;
        }

        let (base, index_offset) = self.prepare_segment(first, count, sort_key, N * (1 + primitives.size_hint().0));
        let base_u32 = base as u32;
        for i in first_primitive {
            self.indexes.push((base_u32 + i) as u16);
        }
        for primitive in primitives {
            for i in primitive {
                self.indexes.push((base_u32 + i) as u16);
            }
        }
        self.finish_segment(count, index_offset);
        base
    }

    /// Reserves index space and selects or creates the segment that will hold
    /// a mesh of `count` vertices starting at `first`, returning `(base, index_offset)`.
    #[inline(never)]
    fn prepare_segment(&mut self, first: usize, count: usize, sort_key: f32, reserve_indexes: usize) -> (usize, usize) {
        let index_offset = self.indexes.len();
        self.indexes.reserve(reserve_indexes);
        let segment = match self.segments.last_mut() {
            Some(last)
                if last.vertex_offset + last.vertex_length == first
                    && last.vertex_length + count <= MAX_SEGMENT_VERTICES
                    && last.sort_key.total_cmp(&sort_key).is_eq() =>
            {
                last
            }
            _ => self.segments.push_mut(SegmentBase { sort_key, ..SegmentBase::new(first, index_offset) }),
        };
        (segment.vertex_length, index_offset)
    }

    /// Updates the current segment's lengths after pushing indices starting at
    /// `index_offset`.
    #[inline(never)]
    fn finish_segment(&mut self, count: usize, index_offset: usize) {
        if let Some(segment) = self.segments.last_mut() {
            segment.vertex_length += count;
            segment.index_length += self.indexes.len() - index_offset;
        }
    }

    /// Spreads `flat` primitives (`stride` indices each) of the `count`
    /// vertices from `first`, which end the vertex buffer, over segments,
    /// appending copied vertices to `vertices`.
    #[inline(never)]
    fn add_split_flat(
        &mut self,
        vertices: &mut dyn VertexBuffer,
        first: usize,
        count: usize,
        sort_key: f32,
        stride: usize,
        flat: &[u32],
    ) {
        let end = first + count;
        let mut copies = Vec::new();
        // Where each mesh vertex was last put in the vertex buffer, and the
        // segment being filled; it draws the vertices in that range.
        let mut placed: Vec<usize> = (first..end).collect();
        let mut segment =
            SegmentBase { sort_key, ..SegmentBase::with_lengths(first, self.indexes.len(), MAX_SEGMENT_VERTICES, 0) };
        let drawn = |segment: &SegmentBase, at: usize| {
            (segment.vertex_offset..segment.vertex_offset + segment.vertex_length).contains(&at)
        };
        for primitive in flat.chunks_exact(stride) {
            let mut missing = 0;
            for &i in primitive {
                if !drawn(&segment, placed[i as usize]) {
                    missing += 1;
                }
            }
            if segment.vertex_length + missing > MAX_SEGMENT_VERTICES {
                let next = SegmentBase { sort_key, ..SegmentBase::new(end + copies.len(), self.indexes.len()) };
                let full = std::mem::replace(&mut segment, next);
                // The first may have drawn nothing in place.
                if full.index_length > 0 {
                    self.segments.push(full);
                }
            }
            for &i in primitive {
                let i = i as usize;
                if !drawn(&segment, placed[i]) {
                    copies.push(first + i);
                    placed[i] = end + copies.len() - 1;
                    segment.vertex_length += 1;
                }
                self.indexes.push((placed[i] - segment.vertex_offset) as u16);
            }
            segment.index_length += stride;
        }
        self.segments.push(segment);
        for source in copies {
            vertices.push_copy(source);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The primitives a draw of every segment fetches, as vertex values.
    fn drawn<const N: usize>(vertices: &[u32], indexes: &[u16], segments: &[SegmentBase]) -> Vec<[u32; N]> {
        segments
            .iter()
            .flat_map(|segment| {
                assert!(segment.vertex_length <= MAX_SEGMENT_VERTICES);
                assert!(segment.index_length > 0);
                assert!(segment.vertex_offset + segment.vertex_length <= vertices.len());
                indexes[segment.index_offset..segment.index_offset + segment.index_length]
                    .as_chunks::<N>()
                    .0
                    .iter()
                    .map(|primitive| {
                        primitive.map(|i| {
                            assert!(usize::from(i) < segment.vertex_length);
                            vertices[segment.vertex_offset + usize::from(i)]
                        })
                    })
            })
            .collect()
    }

    /// Adds a mesh of `count` vertices, numbered on from `vertices.len()`,
    /// and returns the primitives it should draw.
    fn add_mesh<const N: usize>(
        vertices: &mut Vec<u32>,
        indexed: &mut Indexed<'_>,
        count: u32,
        primitives: &[[u32; N]],
    ) -> Vec<[u32; N]> {
        let first = vertices.len();
        vertices.extend(first as u32..first as u32 + count);
        indexed.add(vertices, first, primitives.iter().copied());
        primitives.iter().map(|p| p.map(|i| first as u32 + i)).collect()
    }

    /// A strip of triangles over `count` vertices.
    fn strip(count: u32) -> Vec<[u32; 3]> {
        (2..count).map(|i| [i - 2, i - 1, i]).collect()
    }

    #[test]
    fn meshes_share_a_segment_while_they_fit() {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
        let mut expected = add_mesh(&mut vertices, &mut indexed, 40_000, &strip(40_000));
        expected.extend(add_mesh(&mut vertices, &mut indexed, 20_000, &strip(20_000)));
        expected.extend(add_mesh(&mut vertices, &mut indexed, 10_000, &strip(10_000)));
        assert_eq!(segments.len(), 2);
        assert_eq!(drawn::<3>(&vertices, &indexes, &segments), expected);
    }

    #[test]
    fn a_mesh_continues_a_segment_only_where_it_ends() {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
        let mut expected = add_mesh(&mut vertices, &mut indexed, 3, &[[0, 1, 2]]);
        // Vertices that the segments don't draw, such as another index
        // buffer's.
        vertices.extend([100, 101]);
        expected.extend(add_mesh(&mut vertices, &mut indexed, 3, &[[0, 1, 2]]));
        assert_eq!(segments.len(), 2);
        assert_eq!(drawn::<3>(&vertices, &indexes, &segments), expected);
    }

    #[test]
    fn a_mesh_continues_a_segment_only_of_its_sort_key() {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
        let mut offsets = Vec::new();
        for sort_key in [1.0, 1.0, 2.0] {
            let first = vertices.len();
            vertices.extend([0u32; 3]);
            offsets.push(indexed.add_keyed(&mut vertices, first, sort_key, [[0, 1, 2]]));
        }
        assert_eq!(offsets, [0, 3, 0]);
        let keys: Vec<(f32, usize)> = segments.iter().map(|s| (s.sort_key, s.vertex_length)).collect();
        assert_eq!(keys, [(1.0, 6), (2.0, 3)]);
    }

    #[test]
    fn a_mesh_without_primitives_adds_no_segment() {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
        add_mesh::<2>(&mut vertices, &mut indexed, 3, &[]);
        assert_eq!(segments, []);
    }

    #[test]
    fn a_mesh_larger_than_a_segment_is_spread_over_several() {
        for count in [70_000, 200_000] {
            let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
            let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
            let mut expected = add_mesh(&mut vertices, &mut indexed, 3, &[[0, 1, 2]]);
            // A strip, and triangles that reach back to its start.
            let mut primitives = strip(count);
            primitives.extend((1..count).step_by(9_999).map(|i| [0, i - 1, i]));
            expected.extend(add_mesh(&mut vertices, &mut indexed, count, &primitives));
            expected.extend(add_mesh(&mut vertices, &mut indexed, 3, &[[0, 1, 2]]));
            assert_eq!(drawn::<3>(&vertices, &indexes, &segments), expected);
            // The first of the large mesh's segments draws its vertices in
            // place.
            assert_eq!((segments[1].vertex_offset, segments[1].vertex_length), (3, MAX_SEGMENT_VERTICES));
        }
    }

    #[test]
    fn a_large_mesh_whose_first_primitive_reaches_past_a_segment_starts_with_copies() {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
        let expected = add_mesh(&mut vertices, &mut indexed, 70_000, &[[0, 69_998, 69_999], [0, 1, 2]]);
        assert_eq!(drawn::<3>(&vertices, &indexes, &segments), expected);
    }

    #[test]
    fn lines_of_a_large_mesh_copy_the_vertices_they_use() {
        let (mut vertices, mut indexes, mut segments) = (Vec::new(), Vec::new(), Vec::new());
        let mut indexed = Indexed { indexes: &mut indexes, segments: &mut segments };
        let ring: Vec<[u32; 2]> = (0..100_000).map(|i| [i, (i + 1) % 100_000]).collect();
        let expected = add_mesh(&mut vertices, &mut indexed, 100_000, &ring);
        assert_eq!(drawn::<2>(&vertices, &indexes, &segments), expected);
    }
}
