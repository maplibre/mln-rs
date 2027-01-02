//! The color relief layer type, which [`register`] adds to a registry: its
//! programs, the blocks they read, and their text in each language.

pub(crate) mod layer;
#[rustfmt::skip]
mod glsl;
mod hlsl;
#[rustfmt::skip]
mod msl;
pub mod programs;
pub mod ubo;
mod wgsl;

#[cfg(all(target_family = "wasm", mln_wasm_split))]
crate::layers::define_lazy_layer_split!(
    chunk: "color_relief",
    load_fn: __wasm_split_load_color_relief,
    import_fn: __wasm_split_00color_relief00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00color_relief00_export_00000000000000000000000000000001",
    layer: super::layer::RenderColorReliefLayer,
);

/// Adds the `color-relief` layer type. Fails when an earlier registration took its
/// name.
pub fn register(
    builder: &mut mln_engine::RegistryBuilder,
) -> Result<(), mln_style::expression::functions::RegisterError> {
    #[cfg(all(target_family = "wasm", mln_wasm_split))]
    {
        builder.add_lazy_layer_type::<mln_style::layers::ColorRelief>(split::chunk(), split::init, None)
    }
    #[cfg(not(all(target_family = "wasm", mln_wasm_split)))]
    {
        builder.add_layer_type::<layer::RenderColorReliefLayer>()
    }
}
