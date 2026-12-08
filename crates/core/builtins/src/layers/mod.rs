//! The style specification's layer types: their render halves, whose style
//! halves are `mln_style::layers`', through the engine's layer contract
//! (`mln_engine::layer`). Each type's module holds its render layer, its
//! programs, their blocks and shaders, and its layout, bucket and meshes;
//! symbol's holds its participant in placement too, through the engine's
//! placement contract (`mln_engine::placement`).

mod atlas_binding;
pub mod background;
pub mod circle;
mod color_ramp;
pub mod color_relief;
pub mod fill;
pub mod fill_extrusion;
pub mod heatmap;
pub mod hillshade;
pub mod line;
mod pattern;
mod pattern_layout;
mod point_grid;
mod quads;
pub mod raster;
mod segments;
mod subdivision;
pub mod symbol;
mod tessellator;

use std::cmp::Ordering;

use mln_engine::RegistryBuilder;
use mln_engine::camera::View;
use mln_engine::draw::{
    Depth, Draw, DrawRange, Group, IndexBuffer, LayerFrame, Mesh, MeshDesc, Resources, Textures, VertexBinding,
};
use mln_engine::tile::{OverscaledTileID, UnwrappedTileID};
use mln_gfx::gpu::ShaderKey;
use mln_gfx::shaders::block::UniformBlock;
use mln_gfx::shaders::layer_ubo::ProjectionUBO;
use mln_gfx::texture2d::SamplerState;
use mln_gfx::types::{TextureFilterType, TextureWrapType};
use mln_gfx::{ColorMode, CullFaceMode, DepthMaskType, DrawMode};
use mln_style::bitmap::PremultipliedImage;
use mln_style::constants::TILE_SIZE_D;
use mln_style::expression::functions::RegisterError;
use mln_style::sort;
#[cfg(not(target_family = "wasm"))]
use smallvec::SmallVec;

/// Adds the style specification's layer types, each as its module's
/// `register` does. Fails for a name that an earlier call took.
pub fn register_layer_types(builder: &mut RegistryBuilder) -> Result<(), RegisterError> {
    fill::register(builder)?;
    line::register(builder)?;
    circle::register(builder)?;
    raster::register(builder)?;
    background::register(builder)?;
    hillshade::register(builder)?;
    color_relief::register(builder)?;
    fill_extrusion::register(builder)?;
    heatmap::register(builder)?;
    symbol::register(builder)
}

/// Orders features by their sort keys, as a layer's `*-sort-key` asks: a
/// later feature goes before earlier ones with an equal key, and features
/// with a NaN key go first.
fn sort_by_sort_key<T>(features: &mut [T], sort_key: impl Fn(&T) -> f32) {
    features.reverse();
    // Stable, so the reversal orders the features with equal keys.
    sort::sort_by(features, |a, b| compare_sort_keys(sort_key(a), sort_key(b)));
}

/// The order of two sort keys that [`sort_by_sort_key`] sorts by: NaN
/// first, and zeros of either sign equal.
fn compare_sort_keys(a: f32, b: f32) -> Ordering {
    a.partial_cmp(&b).unwrap_or_else(|| b.is_nan().cmp(&a.is_nan()))
}

/// Whether every texel of `image` is opaque, so that a draw of it at full
/// opacity covers what is under it.
fn opaque_image(image: &PremultipliedImage) -> bool {
    !image.data.is_empty() && image.data.as_chunks::<4>().0.iter().all(|texel| texel[3] == u8::MAX)
}

/// How a draw of a 2D layer that is `opaque` blends and draws: an opaque
/// one draws unblended, which its alpha of 1 makes the same as blending it,
/// and writes the layer's depth, in the opaque pass where its layer draws
/// there; another blends, in the translucent pass.
fn opaque_2d(opaque: bool, order: i64) -> (ColorMode, Draw) {
    let (color_mode, mask) = if opaque {
        (ColorMode::unblended(), DepthMaskType::ReadWrite)
    } else {
        (ColorMode::alpha_blended(), DepthMaskType::ReadOnly)
    };
    let draw = Draw { order, opaque, depth: Depth::Layer { sub_layer: 0, mask }, ..Draw::DEFAULT };
    (color_mode, draw)
}

/// A data-driven property's largest value over a bucket's features, from its
/// binder's `statistics_max`, or else its constant value or default.
pub(crate) fn evaluated_or_max(
    evaluated_constant: Option<f32>,
    default_value: f32,
    statistics_max: Option<f32>,
) -> f32 {
    match statistics_max {
        Some(max) => max,
        None => evaluated_constant.unwrap_or(default_value),
    }
}

/// Clamped 2D sampler with `filter`.
#[cfg_attr(target_arch = "wasm32", inline(never))]
pub(crate) fn clamp_sampler(filter: TextureFilterType) -> SamplerState {
    SamplerState { filter, wrap_u: TextureWrapType::Clamp, wrap_v: TextureWrapType::Clamp, ..Default::default() }
}

/// Builds a standard non-instanced, unculled triangle mesh.
#[cfg_attr(target_arch = "wasm32", inline(never))]
#[expect(clippy::too_many_arguments, reason = "shared MeshDesc builder across layers")]
pub(crate) fn triangle_mesh(
    res: &mut Resources<'_>,
    shader: ShaderKey,
    color_mode: ColorMode,
    vertices: Vec<VertexBinding>,
    vertex_count: usize,
    indexes: IndexBuffer,
    ranges: Vec<DrawRange>,
    textures: Textures,
) -> Mesh {
    res.mesh(MeshDesc {
        shader,
        color_mode,
        cull_face_mode: CullFaceMode::disabled(),
        mode: DrawMode::Triangles(),
        vertices,
        vertex_count,
        instances: None,
        indexes,
        ranges,
        textures,
    })
}

/// Sets a shared uniform block on `group`.
#[inline]
pub(crate) fn push_block<T: UniformBlock>(group: &mut Group, block: &T) {
    #[cfg(target_family = "wasm")]
    {
        let res = group.block_raw(T::BLOCK, bytemuck::bytes_of(block));
        debug_assert!(res.is_ok());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        group.block(block);
    }
}

/// Pushes a non-tile draw with no per-draw uniform blocks.
#[inline]
pub(crate) fn push_draw_empty(group: &mut Group, mesh: &Mesh, draw: Draw) {
    #[cfg(target_family = "wasm")]
    {
        let res = group.push_raw(mesh, draw, &[]);
        debug_assert!(res.is_ok());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        group.push(mesh, draw, ());
    }
}

/// Pushes a non-tile draw with two per-draw uniform blocks.
#[inline]
pub(crate) fn push_draw2<A: UniformBlock, B: UniformBlock>(group: &mut Group, mesh: &Mesh, draw: Draw, a: &A, b: &B) {
    #[cfg(target_family = "wasm")]
    {
        let res = group.push_raw(mesh, draw, &[bytemuck::bytes_of(a), bytemuck::bytes_of(b)]);
        debug_assert!(res.is_ok());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        group.push(mesh, draw, (*a, *b));
    }
}

/// Pushes a tile draw with one per-draw uniform block.
#[inline]
pub(crate) fn push_draw_at<B: UniformBlock>(
    group: &mut Group,
    mesh: &Mesh,
    tile: OverscaledTileID,
    projection: &ProjectionUBO,
    draw: Draw,
    block: &B,
) {
    #[cfg(target_family = "wasm")]
    {
        let res = group.push_at_raw(mesh, tile, projection, draw, &[bytemuck::bytes_of(block)]);
        debug_assert!(res.is_ok());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        group.push_at(mesh, tile, projection, draw, *block);
    }
}

/// Pushes a tile draw with two per-draw uniform blocks.
#[inline]
pub(crate) fn push_draw_at2<A: UniformBlock, B: UniformBlock>(
    group: &mut Group,
    mesh: &Mesh,
    tile: OverscaledTileID,
    projection: &ProjectionUBO,
    draw: Draw,
    a: &A,
    b: &B,
) {
    #[cfg(target_family = "wasm")]
    {
        let res = group.push_at_raw(mesh, tile, projection, draw, &[bytemuck::bytes_of(a), bytemuck::bytes_of(b)]);
        debug_assert!(res.is_ok());
    }
    #[cfg(not(target_family = "wasm"))]
    {
        group.push_at(mesh, tile, projection, draw, (*a, *b));
    }
}

/// Whether `tiles` are pairwise disjoint in tile space (no duplicates and no
/// ancestor/descendant pair within the same world copy). Flat 2D fill and line
/// layers on backends with [`Caps::shader_tile_clip`](mln_gfx::gpu::Caps::shader_tile_clip)
/// clip disjoint tiles in their shader rather than drawing per-tile stencil masks.
#[cfg(test)]
fn tiles_are_disjoint(tiles: impl IntoIterator<Item = UnwrappedTileID>) -> bool {
    tiles_are_disjoint_iter(&mut tiles.into_iter())
}

#[inline(never)]
fn tiles_are_disjoint_iter(tiles: &mut dyn Iterator<Item = UnwrappedTileID>) -> bool {
    #[cfg(not(target_family = "wasm"))]
    let mut list: SmallVec<[UnwrappedTileID; 64]> = tiles.collect();
    #[cfg(target_family = "wasm")]
    let mut list: Vec<UnwrappedTileID> = tiles.collect();
    if list.len() <= 1 {
        return true;
    }
    let mut min_z = u8::MAX;
    for tile in &list {
        min_z = min_z.min(tile.canonical.z);
    }
    sort::sort(&mut list);
    for i in 1..list.len() {
        if list[i - 1] == list[i] {
            return false;
        }
    }
    for &tile in &list {
        let mut z = tile.canonical.z;
        while z > min_z {
            z -= 1;
            let ancestor = UnwrappedTileID::with_wrap(tile.wrap, tile.canonical.scaled_to(z));
            if list.binary_search(&ancestor).is_ok() {
                return false;
            }
        }
    }
    true
}

/// Whether flat 2D fill and line layers clip `tiles` in their shader rather
/// than drawing per-tile stencil masks.
pub(crate) fn use_shader_tile_clip(
    res: &Resources<'_>,
    frame: &LayerFrame<'_>,
    tiles: impl IntoIterator<Item = UnwrappedTileID>,
) -> bool {
    res.caps().shader_tile_clip
        && !frame.is_drape()
        && !frame.view.is_globe()
        && !frame.terrain
        && tiles_are_disjoint_iter(&mut tiles.into_iter())
}

/// A tile's origin in pixels at the view's nearest integer zoom and its
/// tile-units-to-pixels scale, for pattern alignment (`get_pattern_pos`).
pub(crate) struct PatternTileCoords {
    pub(crate) pixel_coord_upper: [f32; 2],
    pub(crate) pixel_coord_lower: [f32; 2],
    pub(crate) tile_units_to_pixels: f32,
}

#[inline(never)]
pub(crate) fn pattern_tile_coords(tile_id: &UnwrappedTileID, state: &View) -> PatternTileCoords {
    let int_zoom = state.integer_zoom();
    let zoom_scale = mln_engine::camera::zoom_scale(f64::from(tile_id.canonical.z));
    let nearest_zoom_scale = mln_engine::camera::zoom_scale(f64::from(int_zoom) - f64::from(tile_id.canonical.z));
    let tile_size_at_nearest_zoom = (TILE_SIZE_D * nearest_zoom_scale) as i32;
    let pixel_x = (f64::from(tile_size_at_nearest_zoom)
        * (f64::from(tile_id.canonical.x) + f64::from(tile_id.wrap) * zoom_scale)) as i32;
    let pixel_y = tile_size_at_nearest_zoom.wrapping_mul(tile_id.canonical.y as i32);
    let pix_to_tile = tile_id.pixels_to_tile_units(1.0, f32::from(int_zoom));
    PatternTileCoords {
        pixel_coord_upper: [(pixel_x >> 16) as f32, (pixel_y >> 16) as f32],
        pixel_coord_lower: [(pixel_x & 0xFFFF) as f32, (pixel_y & 0xFFFF) as f32],
        tile_units_to_pixels: if pix_to_tile == 0.0 { 0.0 } else { 1.0 / pix_to_tile },
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests {
    use mln_style::tile_id::CanonicalTileID;

    use super::*;

    fn tile(wrap: i16, z: u8, x: u32, y: u32) -> UnwrappedTileID {
        UnwrappedTileID::with_wrap(wrap, CanonicalTileID::new(z, x, y))
    }

    #[test]
    fn tiles_are_disjoint_handles_uniform_mixed_wrap_and_overlap_cases() {
        let cases: &[(&str, &[UnwrappedTileID], bool)] = &[
            ("empty", &[], true),
            ("single", &[tile(0, 14, 10, 20)], true),
            ("same-zoom distinct", &[tile(0, 14, 10, 20), tile(0, 14, 11, 20), tile(0, 14, 10, 21)], true),
            ("duplicate", &[tile(0, 14, 10, 20), tile(0, 14, 10, 20)], false),
            ("same canonical different wrap", &[tile(0, 0, 0, 0), tile(1, 0, 0, 0)], true),
            ("mixed-zoom disjoint (LOD)", &[tile(0, 13, 5, 10), tile(0, 14, 12, 20), tile(0, 14, 13, 20)], true),
            ("parent and child overlap", &[tile(0, 13, 5, 10), tile(0, 14, 10, 20)], false),
            ("grandparent and grandchild overlap", &[tile(0, 12, 2, 5), tile(0, 14, 11, 23)], false),
            ("ancestor in different wrap does not overlap", &[tile(0, 13, 5, 10), tile(1, 14, 10, 20)], true),
        ];
        for &(name, tiles, expected) in cases {
            assert_eq!(tiles_are_disjoint(tiles.iter().copied()), expected, "{name}");
        }
    }
}
