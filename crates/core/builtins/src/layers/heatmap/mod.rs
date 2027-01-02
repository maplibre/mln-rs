//! The heatmap layer type, which [`register`] adds to a registry: its programs,
//! the blocks they read, and their text in each language.

pub(crate) mod bucket;
pub(crate) mod layer;
pub(crate) mod layout;
mod mask;
#[rustfmt::skip]
mod glsl;
mod hlsl;
#[rustfmt::skip]
mod msl;
pub mod programs;
mod shape;
pub mod ubo;
mod wgsl;

/// Upper bound on `heatmap-radius` in logical pixels, matching the heatmap
/// shaders' clamp so extreme finite values do not overflow float32 extrusion
/// precision or query expansion.
pub(crate) const MAX_HEATMAP_RADIUS: f32 = 2048.0;

#[cfg(all(target_family = "wasm", mln_wasm_split))]
crate::layers::define_lazy_layer_split!(
    chunk: "heatmap",
    load_fn: __wasm_split_load_heatmap,
    import_fn: __wasm_split_00heatmap00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00heatmap00_export_00000000000000000000000000000001",
    layer: super::layer::RenderHeatmapLayer,
);

/// Adds the `heatmap` layer type. Fails when an earlier registration took its
/// name.
pub fn register(
    builder: &mut mln_engine::RegistryBuilder,
) -> Result<(), mln_style::expression::functions::RegisterError> {
    #[cfg(all(target_family = "wasm", mln_wasm_split))]
    {
        builder.add_lazy_layer_type::<mln_style::layers::Heatmap>(split::chunk(), split::init, None)
    }
    #[cfg(not(all(target_family = "wasm", mln_wasm_split)))]
    {
        builder.add_layer_type::<layer::RenderHeatmapLayer>()
    }
}

#[must_use]
pub(crate) fn heatmap_texture_vertices() -> Vec<bucket::HeatmapTextureLayoutVertex> {
    use mln_style::geometry::Point;

    use crate::layers::heatmap::bucket::HeatmapBucket;
    vec![
        HeatmapBucket::texture_vertex(Point::new(0, 0)),
        HeatmapBucket::texture_vertex(Point::new(1, 0)),
        HeatmapBucket::texture_vertex(Point::new(0, 1)),
        HeatmapBucket::texture_vertex(Point::new(1, 1)),
    ]
}
