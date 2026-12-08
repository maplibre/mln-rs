//! The built-in layers' quads: a tile's, the quads that draw the parts of
//! a raster or raster-dem tile that its mask keeps, and their grids on the
//! globe, which the layers that draw whole tiles share.

use mln_engine::draw::globe::{NORTH_POLE_Y, SOUTH_POLE_Y, tile_mesh};
use mln_engine::draw::{
    DrawRange, IndexBuffer, Mesh, Resources, Textures, VertexAttribute, VertexBinding, VertexBuffer,
};
use mln_engine::layer::RasterLayoutVertex;
use mln_gfx::gpu::ShaderKey;
use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::{AttributeDataType, ColorMode};
use mln_style::collections::VecSet;
use mln_style::constants::EXTENT;
use mln_style::geometry::Point;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::tile_id::CanonicalTileID;

#[cfg(not(target_family = "wasm"))]
use crate::layers::segments::MAX_SEGMENT_VERTICES;
use crate::layers::segments::{Indexed, SegmentBase};
use crate::layers::triangle_mesh;

/// The parts of a raster or raster-dem tile's extent that it draws: the
/// whole tile's, `(0, 0, 0)`, unless better tiles cover some of it.
pub(crate) type TileMask = VecSet<CanonicalTileID>;

/// The most quads a segment draws: as many as its 16-bit indices reach.
#[cfg(not(target_family = "wasm"))]
const SEGMENT_QUADS: usize = MAX_SEGMENT_VERTICES / 4;

/// The attributes of position-only vertices, `[i16; 2]` each.
const POSITION: &[VertexAttribute] = &[VertexAttribute { name: "pos", format: AttributeDataType::Short2, offset: 0 }];

/// `buffer`'s position-only vertices, `[i16; 2]` each, as the attribute
/// `pos`.
#[must_use]
pub(crate) fn positions(buffer: &VertexBuffer) -> VertexBinding {
    VertexBinding::new(buffer, size_of::<[i16; 2]>() as u32, POSITION)
}

/// The tile's four corners, as position-only vertices (`a_pos`).
pub(crate) const TILE_VERTICES: [[i16; 2]; 4] =
    [[0, 0], [EXTENT as i16, 0], [0, EXTENT as i16], [EXTENT as i16, EXTENT as i16]];

/// The two triangles of a quad of four vertices: top left, top right,
/// bottom left, bottom right.
pub(crate) const QUAD_TRIANGLE_INDICES: [u16; 6] = [0, 1, 2, 1, 2, 3];

/// The draw call of a quad's two triangles.
pub(crate) const QUAD_RANGE: DrawRange = DrawRange::indexes(6);

/// The quad of a whole tile that samples a whole image.
#[must_use]
fn raster_vertices() -> [RasterLayoutVertex; 4] {
    let e = EXTENT as i16;
    let t = EXTENT as u16;
    [
        RasterLayoutVertex::new(Point::new(0, 0), Point::new(0, 0)),
        RasterLayoutVertex::new(Point::new(e, 0), Point::new(t, 0)),
        RasterLayoutVertex::new(Point::new(0, e), Point::new(0, t)),
        RasterLayoutVertex::new(Point::new(e, e), Point::new(t, t)),
    ]
}

/// The draw calls that draw `quads` quads that are in the vertex buffer,
/// one after the other, from the shared quad indexes
/// ([`Resources::quad_indexes`]).
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub(crate) fn quads_ranges(quads: usize) -> Vec<DrawRange> {
    let mut out = Vec::with_capacity(quads.div_ceil(SEGMENT_QUADS));
    let mut first = 0;
    while first < quads {
        let count = SEGMENT_QUADS.min(quads - first);
        out.push(SegmentBase::with_lengths(4 * first, 0, 4 * count, 6 * count).range());
        first += SEGMENT_QUADS;
    }
    out
}

/// The draw calls that draw `quads` quads from the shared quad indexes
/// ([`Resources::quad_indexes`]), for a shader that reads each quad from
/// storage buffers by its number: the instance index plus the vertex index
/// over four. Each call starts at its first quad's instance, not vertex.
#[cfg(not(target_family = "wasm"))]
#[must_use]
pub(crate) fn pulled_quads_ranges(quads: usize) -> Vec<DrawRange> {
    let mut ranges = quads_ranges(quads);
    for range in &mut ranges {
        range.first_instance = range.base_vertex as u32 / 4;
        range.base_vertex = 0;
    }
    ranges
}

/// The vertices, indices and segments of a quad for each tile of `mask`,
/// none for a mask that keeps the whole tile, which draws the tile's quad.
#[must_use]
fn mask_quads(mask: &TileMask) -> (Vec<RasterLayoutVertex>, Vec<u16>, Vec<SegmentBase>) {
    let mut vertices = Vec::new();
    let (mut indices, mut segments) = (Vec::new(), Vec::new());
    if mask.len() == 1 && mask.first() == Some(&CanonicalTileID::new(0, 0, 0)) {
        return (vertices, indices, segments);
    }
    for id in mask {
        let extent = EXTENT >> id.z;
        let (left, top) = ((id.x as i32).wrapping_mul(extent), (id.y as i32).wrapping_mul(extent));
        let first = vertices.len();
        for (x, y) in [(left, top), (left + extent, top), (left, top + extent), (left + extent, top + extent)] {
            vertices.push(RasterLayoutVertex::new(Point::new(x as i16, y as i16), Point::new(x as u16, y as u16)));
        }
        let mut triangles = Indexed { indexes: &mut indices, segments: &mut segments };
        triangles.add_slice(&mut vertices, first, &[[0, 1, 2], [1, 2, 3]]);
    }
    (vertices, indices, segments)
}

/// The pole-capped globe grid of the parts of a tile that its mask keeps:
/// its vertices, indices and segments. Each part is gridded like the tile
/// it stands in for, so it meets that tile's neighbours edge to edge;
/// texture positions stay inside the tile so the pole rows sample the
/// tile's edge.
struct GlobeMeshData {
    vertices: Vec<RasterLayoutVertex>,
    indices: Vec<u16>,
    segments: Vec<SegmentBase>,
}

/// The globe grid of the parts of the tile `canonical` that `mask` keeps.
fn globe_mesh_data(canonical: &CanonicalTileID, mask: &TileMask) -> GlobeMeshData {
    let mut vertices = Vec::new();
    let (mut indices, mut segments) = (Vec::new(), Vec::new());
    for part in mask {
        // The part's grid is the grid of the tile it stands in for.
        let z = canonical.z.wrapping_add(part.z);
        let stands_for = CanonicalTileID::new(z, (canonical.x << part.z) + part.x, (canonical.y << part.z) + part.y);
        let mesh = tile_mesh(&stands_for, false, SubdivisionGranularitySetting::globe().tile);
        let first = vertices.len();
        let extent = EXTENT >> part.z;
        for &[x, y] in &mesh.vertices {
            let position = Point::new(
                (part.x as i32 * extent + (i32::from(x) >> part.z)) as i16,
                if y == NORTH_POLE_Y || y == SOUTH_POLE_Y {
                    y
                } else {
                    (part.y as i32 * extent + (i32::from(y) >> part.z)) as i16
                },
            );
            // Texture positions stay inside the tile.
            let clamp = |value: i16| i32::from(value).clamp(0, EXTENT) as u16;
            let texture = Point::new(clamp(position.x), clamp(position.y));
            vertices.push(RasterLayoutVertex::new(position, texture));
        }
        let mut triangles = Indexed { indexes: &mut indices, segments: &mut segments };
        triangles.add_u16_triangles(&mut vertices, first, &mesh.triangles);
    }
    GlobeMeshData { vertices, indices, segments }
}

/// Shared mesh constructor for raster, hillshade, and color-relief tile draws.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn raster_tile_mesh(
    res: &mut Resources<'_>,
    shader: ShaderKey,
    color_mode: ColorMode,
    geometry: TileGeometry,
    textures: Textures,
) -> Mesh {
    triangle_mesh(
        res,
        shader,
        color_mode,
        vec![VertexBinding::of::<RasterLayoutVertex>(&geometry.vertices)],
        geometry.vertex_count,
        geometry.indexes,
        geometry.ranges,
        textures,
    )
}

/// The geometry of a raster or raster-dem tile's draw: `vertex_count`
/// vertices of `vertices`, and `ranges` of `indexes`.
#[derive(Clone)]
pub(crate) struct TileGeometry {
    pub(crate) vertices: VertexBuffer,
    pub(crate) vertex_count: usize,
    pub(crate) indexes: IndexBuffer,
    pub(crate) ranges: Vec<DrawRange>,
}

impl TileGeometry {
    /// The geometry of `vertices`, drawn by `segments` of `indices`, made
    /// through `res`.
    fn new(
        res: &mut Resources<'_>,
        vertices: &[RasterLayoutVertex],
        indices: &[u16],
        segments: &[SegmentBase],
    ) -> TileGeometry {
        TileGeometry {
            vertices: res.vertices(vertices),
            vertex_count: vertices.len(),
            indexes: res.indexes(indices),
            ranges: crate::layers::segments::segment_ranges(segments),
        }
    }
}

/// A layer's geometry of raster or raster-dem tiles by their masks: the
/// whole tile's quad, made once, and the globe's grids.
pub(crate) struct MaskedTileGeometry {
    quad: Option<(VertexBuffer, IndexBuffer)>,
    globe_meshes: GlobeTileMeshCache,
}

impl MaskedTileGeometry {
    #[must_use]
    pub(crate) fn new() -> Self {
        MaskedTileGeometry { quad: None, globe_meshes: GlobeTileMeshCache::new() }
    }

    /// The whole tile's quad, made through `res` the first time.
    pub(crate) fn quad(&mut self, res: &mut Resources<'_>) -> TileGeometry {
        let (vertices, indexes) =
            self.quad.get_or_insert_with(|| (res.vertices(&raster_vertices()), res.indexes(&QUAD_TRIANGLE_INDICES)));
        TileGeometry { vertices: vertices.clone(), vertex_count: 4, indexes: indexes.clone(), ranges: vec![QUAD_RANGE] }
    }

    /// The geometry of the parts of the tile `canonical` that `mask` keeps,
    /// made through `res`: on the globe, the pole-capped grid of them, and
    /// otherwise the mask's quads, the whole tile's quad, or nothing for a
    /// tile that better tiles cover.
    pub(crate) fn of_mask(
        &mut self,
        res: &mut Resources<'_>,
        projection: ProjectionVariant,
        canonical: &CanonicalTileID,
        mask: &TileMask,
    ) -> TileGeometry {
        if projection == ProjectionVariant::Globe {
            return self.globe_meshes.get(res, canonical, mask).clone();
        }
        if mask.is_empty() {
            return TileGeometry { vertex_count: 0, ranges: Vec::new(), ..self.quad(res) };
        }
        let (vertices, indices, segments) = mask_quads(mask);
        if vertices.is_empty() {
            return self.quad(res);
        }
        TileGeometry::new(res, &vertices, &indices, &segments)
    }

    /// Lets go of the globe's grids in a frame of plain Mercator.
    pub(crate) fn prepare(&mut self, projection: ProjectionVariant) {
        if projection == ProjectionVariant::Mercator {
            self.globe_meshes.clear();
        }
    }
}

struct Entry {
    mesh: TileGeometry,
    last_use: u64,
}

/// The grids a layer has built so far, one per zoom, pole row and mask: the
/// mesh depends on nothing else.
struct GlobeTileMeshCache {
    uses: u64,
    meshes: Vec<((u8, bool, bool, TileMask), Entry)>,
}

impl GlobeTileMeshCache {
    const MAX_MESHES: usize = 64;

    /// An empty cache.
    #[must_use]
    fn new() -> Self {
        GlobeTileMeshCache { uses: 0, meshes: Vec::new() }
    }

    /// The globe grid of the parts of the tile `canonical` that `mask`
    /// keeps, made through `res`.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn get(&mut self, res: &mut Resources<'_>, canonical: &CanonicalTileID, mask: &TileMask) -> &TileGeometry {
        let top = canonical.y == 0;
        let bottom = canonical.y == (1u32 << canonical.z) - 1;
        self.uses += 1;
        if let Some(pos) =
            self.meshes.iter().position(|((z, t, b, m), _)| *z == canonical.z && *t == top && *b == bottom && m == mask)
        {
            self.meshes[pos].1.last_use = self.uses;
            return &self.meshes[pos].1.mesh;
        }
        // Tiles that are loading go through many masks; the one used longest
        // ago makes room, so the meshes every frame draws stay. The draws share
        // the meshes' buffers, so they keep theirs.
        if self.meshes.len() >= Self::MAX_MESHES {
            let mut oldest = 0usize;
            let mut min_use = self.meshes[0].1.last_use;
            for (i, (_, entry)) in self.meshes.iter().enumerate().skip(1) {
                if entry.last_use < min_use {
                    min_use = entry.last_use;
                    oldest = i;
                }
            }
            self.meshes.swap_remove(oldest);
        }
        let GlobeMeshData { vertices, indices, segments } = globe_mesh_data(canonical, mask);
        let entry = Entry { mesh: TileGeometry::new(res, &vertices, &indices, &segments), last_use: self.uses };
        self.meshes.push(((canonical.z, top, bottom, mask.clone()), entry));
        &self.meshes[self.meshes.len() - 1].1.mesh
    }

    /// Lets go of every mesh.
    fn clear(&mut self) {
        self.meshes.clear();
    }

    #[cfg(test)]
    #[must_use]
    fn len(&self) -> usize {
        self.meshes.len()
    }
}

#[cfg(test)]
#[path = "quads_test.rs"]
mod tests;
