// The globe's depth, which hides 3D geometry behind the horizon: a draw of
// each covering tile's mesh into depth only, before the layers' 3D draws.
// Tiles of one zoom share a mesh, unless they touch a pole; the draws'
// projections are entries of one storage buffer of the pass's.
//
// The planet draws a little farther from the camera than its surface
// ([`ground_setback`], [`DEPTH_SETBACK`]). A layer's geometry on the
// ground, such as an extrusion's roof at height 0, bends onto the sphere
// through a coarser mesh than the planet's, whose chords sag deeper below the
// surface, or through a mesh as fine but split along other diagonals. Drawn
// at the surface, the planet would hide that geometry, in patches that depend
// on the GPU's rounding.

use std::collections::BTreeMap;

use glam::{DMat4, DVec3};
use mln_gfx::color_mode::ColorMode;
use mln_gfx::cull_face_mode::CullFaceMode;
use mln_gfx::gpu::{Gpu, ShaderKey};
use mln_gfx::projection_variant::ProjectionVariant;
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::{AttributeDataType, DepthMaskType, DrawMode};
use mln_style::range::Range;
use mln_style::subdivision_granularity::SubdivisionGranularitySetting;
use mln_style::tile_id::CanonicalTileID;

use crate::camera::{VerticalPerspectiveProjection, View};
use crate::draw::context::Context;
use crate::draw::draws::{Depth, Draw, Group};
use crate::draw::indexes::{DrawIndexes, Indexes};
use crate::draw::objects::{DrawGeometry, Mesh, Textures};
use crate::draw::range::DrawRange;
use crate::draw::store::IndexBuffer;
use crate::draw::vertex_attribute::{SharedAttribute, Uniforms, VertexAttributeArray};
use crate::draw::vertices::VertexBuffer;
use crate::render::globe::tile_mesh::tile_mesh;
use crate::render::paint_parameters::PaintParameters;
use crate::render::update_parameters::UpdateParameters;
use crate::shaders::programs;
use crate::tile::OverscaledTileID;
use crate::tile_store::tile_cover::{TileCoverParameters, tile_cover};

/// Shared GPU geometry for one subdivided globe surface tile key, reused by
/// both [`GlobeDepthPass`] and [`GroundShadowPass`](crate::render::shadow::GroundShadowPass)
/// so they upload a single vertex/index buffer pair per `(zoom, touches_north, touches_south)`.
struct GlobeGroundGeometry {
    vertices: VertexBuffer,
    indexes: IndexBuffer,
    vertex_count: usize,
    index_count: usize,
}

impl GlobeGroundGeometry {
    fn new(context: &mut Context, canonical: &CanonicalTileID) -> Self {
        let mesh = tile_mesh(canonical, true, SubdivisionGranularitySetting::globe().tile);
        let vertex_count = mesh.vertices.len();
        let vertices = context.add_vertices(mesh.vertices);
        let indices = mesh.triangles.as_flattened().to_vec();
        let index_count = indices.len();
        let indexes = context.add_indexes(Indexes::new(indices));
        GlobeGroundGeometry { vertices, indexes, vertex_count, index_count }
    }

    fn draw_geometry(&self) -> DrawGeometry {
        let mut vertices = VertexAttributeArray::new();
        vertices.set_shared(
            "pos",
            SharedAttribute::new(self.vertices.clone(), AttributeDataType::Short2, 0, size_of::<[i16; 2]>() as u32),
        );
        DrawGeometry {
            vertices,
            vertex_count: self.vertex_count,
            mode: DrawMode::Triangles(),
            ranges: vec![DrawRange::indexes(self.index_count)],
            indexes: DrawIndexes::Shared(self.indexes.clone()),
            instances: None,
        }
    }
}

struct GroundMeshEntry {
    geometry: GlobeGroundGeometry,
    depth_mesh: Option<Mesh>,
    shadow_mesh: Option<Mesh>,
    last_drawn: u64,
}

/// Shared cache of subdivided globe ground geometry and per-pass [`Mesh`]es
/// used by [`GlobeDepthPass`] and [`GroundShadowPass`](crate::render::shadow::GroundShadowPass).
#[derive(Default)]
pub(crate) struct GlobeGroundMeshes {
    entries: BTreeMap<MeshKey, GroundMeshEntry>,
    frames: u64,
}

impl GlobeGroundMeshes {
    /// Advances the frame counter on the globe, or releases cached meshes when
    /// leaving globe projection.
    pub(crate) fn begin_frame(&mut self, is_globe: bool) {
        if !is_globe {
            self.clear();
            return;
        }
        self.frames += 1;
    }

    /// Returns the globe-depth [`Mesh`] for `canonical`, sharing its GPU
    /// geometry buffers with the ground-shadow pass.
    pub(crate) fn depth_mesh(
        &mut self,
        context: &mut Context,
        shader: &ShaderKey,
        canonical: &CanonicalTileID,
    ) -> &Mesh {
        let frame = self.frames;
        let entry = self.entry(context, canonical, frame);
        let geometry = &entry.geometry;
        entry.depth_mesh.get_or_insert_with(|| globe_depth_mesh(context, shader, geometry.draw_geometry()))
    }

    /// Returns the ground-shadow [`Mesh`] for `canonical`, sharing its GPU
    /// geometry buffers with [`GlobeDepthPass`].
    pub(crate) fn shadow_mesh(
        &mut self,
        context: &mut Context,
        canonical: &CanonicalTileID,
        make: impl FnOnce(&mut Context, DrawGeometry) -> Mesh,
    ) -> &Mesh {
        let frame = self.frames;
        let entry = self.entry(context, canonical, frame);
        let geometry = &entry.geometry;
        entry.shadow_mesh.get_or_insert_with(|| make(context, geometry.draw_geometry()))
    }

    /// Releases cached depth meshes while preserving shared geometry and shadow
    /// meshes.
    pub(crate) fn clear_depth(&mut self) {
        for entry in self.entries.values_mut() {
            entry.depth_mesh = None;
        }
    }

    /// Releases cached shadow meshes (and their shadow-map texture references)
    /// while preserving shared geometry and depth meshes.
    pub(crate) fn clear_shadow(&mut self) {
        for entry in self.entries.values_mut() {
            entry.shadow_mesh = None;
        }
    }

    /// Drops entries no longer held by any pass, then evicts the least recently
    /// drawn entries beyond [`MAX_MESHES`].
    pub(crate) fn finish_frame(&mut self) {
        self.entries.retain(|_, entry| entry.depth_mesh.is_some() || entry.shadow_mesh.is_some());
        evict_meshes(&mut self.entries, self.frames, |entry| entry.last_drawn);
    }

    /// Releases all cached geometry and meshes.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
    }

    fn entry(&mut self, context: &mut Context, canonical: &CanonicalTileID, frame: u64) -> &mut GroundMeshEntry {
        let key = (canonical.z, canonical.y == 0, canonical.y == (1u32 << canonical.z) - 1);
        let entry = self.entries.entry(key).or_insert_with(|| GroundMeshEntry {
            geometry: GlobeGroundGeometry::new(context, canonical),
            depth_mesh: None,
            shadow_mesh: None,
            last_drawn: frame,
        });
        entry.last_drawn = frame;
        entry
    }
}

/// Writes the planet into the depth buffer ahead of the translucent pass, so
/// that 3D geometry behind the horizon is hidden by the globe the way the 2D
/// layers are by their clip Z.
#[derive(Default)]
pub(crate) struct GlobeDepthPass {
    /// The frame's draws of them, which draw into depth in the translucent
    /// pass.
    frame: Group,
}

/// What a tile's grid depends on: its zoom, and whether it touches the north
/// and the south pole.
type MeshKey = (u8, bool, bool);

/// How many meshes the pass keeps: those the frame draws, and as many of the
/// others, those drawn most recently first, as fit.
const MAX_MESHES: usize = 16;

impl GlobeDepthPass {
    /// `needed` is whether any layer draws 3D geometry this frame; without
    /// one the planet's depth is never read. Returns the covering globe tiles
    /// so other globe ground passes (such as ground shadows) can reuse them.
    pub(crate) fn update(
        &mut self,
        gpu: &mut dyn Gpu,
        context: &mut Context,
        meshes: &mut GlobeGroundMeshes,
        state: &View,
        update_parameters: &UpdateParameters,
        needed: bool,
    ) -> Vec<OverscaledTileID> {
        if !state.is_globe() || !needed {
            self.frame.clear();
            meshes.clear_depth();
            return Vec::new();
        }

        let shader = context.shader_key(&programs::GLOBE_DEPTH, Uniforms::default(), ProjectionVariant::Globe);
        let cover = globe_ground_cover(state, update_parameters);

        for tile_id in &cover {
            let draw = meshes.depth_mesh(context, &shader, &tile_id.canonical);
            let depth = Depth::Volume { mask: DepthMaskType::ReadWrite };
            let projection = globe_ground_projection(state, None, tile_id, DEPTH_SETBACK);
            // The draws draw in the order their meshes were made, and those of
            // one mesh in the cover's order.
            let frame_draw = Draw { order: draw.seq(), depth, ..Draw::DEFAULT };
            self.frame.push_at(draw, *tile_id, &projection, frame_draw, ());
        }
        self.frame.finish(gpu, context, None, []);
        cover
    }

    /// Uploads the meshes of the frame's draws.
    pub(crate) fn upload(&mut self, gpu: &mut dyn Gpu, context: &mut Context) {
        self.frame.upload(gpu, context, None);
    }

    /// Draws the frame's draws of the pass into the open pass of `gpu`, the
    /// context's.
    pub(crate) fn render(&mut self, gpu: &mut dyn Gpu, parameters: &mut PaintParameters<'_>) {
        self.frame.render(gpu, parameters);
    }
}

/// The globe ground tiles covering `view`.
pub(crate) fn globe_ground_cover(view: &View, update_parameters: &UpdateParameters) -> Vec<OverscaledTileID> {
    let zoom = view.integer_zoom();
    tile_cover(
        &TileCoverParameters {
            view,
            zoom_tolerance: update_parameters.tile_lod_zoom_tolerance,
            requested_zoom: None,
            round_zoom: false,
            max_content_elevation: 0.0,
            content_overflows: false,
        },
        zoom,
        Range::new(0u8, zoom),
        None,
    )
}

/// Projects `tile_id` onto the globe surface pushed back by [`ground_setback`]
/// and clip-depth `depth_setback`.
pub(crate) fn globe_ground_projection(
    view: &View,
    proj_matrix: Option<&DMat4>,
    tile_id: &OverscaledTileID,
    depth_setback: f64,
) -> ProjectionUBO {
    let unwrapped = tile_id.to_unwrapped();
    let mut projection = match proj_matrix {
        Some(matrix) => view.projection_data_with(&unwrapped, matrix),
        None => view.projection_data(&unwrapped),
    };
    let setback = ground_setback(tile_id.canonical.z);
    // Away from the camera, in proportion to the distance, so that the
    // planet's outline stays: every point of it at least `setback`
    // back, as the nearest is.
    let camera = projection.camera_position;
    let nearest = (camera.length() - 1.0).max(f64::EPSILON);
    let away = 1.0 + setback / VerticalPerspectiveProjection::GLOBE_RADIUS_METERS / nearest;
    projection.main_matrix *=
        DMat4::from_translation(camera) * DMat4::from_scale(DVec3::splat(away)) * DMat4::from_translation(-camera);
    projection.fallback_matrix *= DMat4::from_translation(DVec3::new(0.0, 0.0, -setback));
    projection.ubo_with_depth(depth_setback, false)
}

/// The planet's depth mesh for shared globe ground `geometry`.
fn globe_depth_mesh(context: &mut Context, shader: &ShaderKey, geometry: DrawGeometry) -> Mesh {
    // The far hemisphere is clockwise on screen on every backend, Vulkan
    // included, since its shaders flip Y.
    Mesh::new(context, shader.clone(), ColorMode::disabled(), CullFaceMode::back_ccw(), geometry, Textures::default())
}

/// Drops the meshes drawn longest ago, never one drawn in `frame`, until at
/// most [`MAX_MESHES`] remain.
fn evict_meshes<T>(meshes: &mut BTreeMap<MeshKey, T>, frame: u64, last_drawn: impl Fn(&T) -> u64) {
    while meshes.len() > MAX_MESHES {
        let oldest = meshes
            .iter()
            .filter(|(_, entry)| last_drawn(entry) < frame)
            .min_by_key(|(_, entry)| last_drawn(entry))
            .map(|(key, _)| *key);
        let Some(oldest) = oldest else {
            break;
        };
        meshes.remove(&oldest);
    }
}

/// How much farther the planet's depth draws, in the clip space depth that
/// runs from 0 to 1: 16 steps of a 24-bit depth buffer, which keep its
/// rounding from mixing the planet's depth with that of geometry on the
/// ground, which [`ground_setback`] leaves within rounding of it where it
/// is small, as at high zooms, and where the globe hands over to the flat
/// map, where both lie on one plane.
const DEPTH_SETBACK: f64 = 1.0 / (1 << 20) as f64;

/// How far, in meters, the planet's depth draws behind its surface along the
/// lines of sight, or below it on the flat map, for a tile at `zoom`: as far
/// as the chords of a tile's geometry on the ground
/// (`SubdivisionGranularitySetting::globe().fill`) sag below the sphere, for
/// tiles up to two zoom levels coarser, such as a source's tiles overscaled
/// or a parent's that shows while a tile loads.
pub(crate) fn ground_setback(zoom: u8) -> f64 {
    let zoom = zoom.saturating_sub(2);
    let granularity = SubdivisionGranularitySetting::globe().fill.granularity_for_zoom_level(zoom);
    // The angle across a cell of the grid that splits the geometry; any
    // triangle inside it is within half its diagonal of a vertex.
    let cell = std::f64::consts::TAU / (2f64.powi(i32::from(zoom)) * f64::from(granularity));
    VerticalPerspectiveProjection::GLOBE_RADIUS_METERS * (1.0 - (cell / std::f64::consts::SQRT_2).cos())
}

#[cfg(test)]
#[path = "depth_pass_test.rs"]
mod tests;
