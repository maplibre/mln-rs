//! The fill extrusion layer type, which [`register`] adds to a registry: its
//! programs, the blocks they read, and their text in each language.

pub(crate) mod bucket;
pub(crate) mod elevation;
pub(crate) mod layer;
#[rustfmt::skip]
mod glsl;
mod hlsl;
#[rustfmt::skip]
mod msl;
pub mod programs;
mod query;
pub(crate) mod rings;
#[cfg(feature = "fill-extrusion-roof")]
pub(crate) mod roof;
pub mod ubo;
mod wgsl;

#[cfg(all(target_family = "wasm", mln_wasm_split))]
crate::layers::define_lazy_layer_split!(
    chunk: "fill_extrusion",
    load_fn: __wasm_split_load_fill_extrusion,
    import_fn: __wasm_split_00fill_extrusion00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00fill_extrusion00_export_00000000000000000000000000000001",
    layer: super::layer::RenderFillExtrusionLayer,
);

#[cfg(all(target_family = "wasm", mln_wasm_split, feature = "fill-extrusion-roof"))]
#[expect(unsafe_code, reason = "wasm-split loader and placeholder import for pitched roof generation")]
pub(super) mod roof_split {
    use std::ffi::c_void;

    use mln_engine::web::split::{LoadCallbackFn, SplitChunk, SplitLoader};
    use mln_style::layer::LayerStyle;
    use mln_style::layers::FillExtrusionLayoutStyle;
    use mln_style::property::{PropValue, ScalarType};
    use mln_style::types::FillExtrusionRoofShapeType;

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_roof(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00roof00_import_00000000000000000000000000000001(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_roof, on_loaded) };
    }

    pub(crate) fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    pub(crate) fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    const fn chunk() -> SplitChunk {
        SplitChunk { name: "roof", is_loaded, preload, ensure_loaded }
    }

    pub(super) fn layout_split(style: &LayerStyle) -> Option<SplitChunk> {
        let layout = FillExtrusionLayoutStyle::new(style.layout());
        let needs_roof = match layout.fill_extrusion_roof_shape() {
            PropValue::Undefined => false,
            PropValue::Constant(value) => {
                FillExtrusionRoofShapeType::from_scalar(value) != Some(FillExtrusionRoofShapeType::Flat)
            }
            PropValue::Expression(_) | PropValue::Map(_) | PropValue::ColorRamp(_) => true,
        };
        needs_roof.then(chunk)
    }

    /// Calls the split roof builder entry point.
    ///
    /// # Safety
    ///
    /// `is_loaded()` must be `true`, and `call` must point to a valid
    /// `BuildCall` expected by `__wasm_split_00roof00_export_00000000000000000000000000000001`.
    pub(crate) unsafe fn call_build(call: *mut c_void) {
        // SAFETY: caller guarantees the roof split chunk is loaded and `call` matches the export's layout.
        unsafe { __wasm_split_00roof00_import_00000000000000000000000000000001(call) };
    }
}

/// Adds the `fill-extrusion` layer type. Fails when an earlier registration took its
/// name.
pub fn register(
    builder: &mut mln_engine::RegistryBuilder,
) -> Result<(), mln_style::expression::functions::RegisterError> {
    #[cfg(all(target_family = "wasm", mln_wasm_split))]
    {
        #[cfg(feature = "fill-extrusion-roof")]
        let extra: Option<fn(&mln_style::layer::LayerStyle) -> Option<mln_engine::web::split::SplitChunk>> =
            Some(roof_split::layout_split);
        #[cfg(not(feature = "fill-extrusion-roof"))]
        let extra = None;
        builder.add_lazy_layer_type::<mln_style::layers::FillExtrusion>(split::chunk(), split::init, extra)
    }
    #[cfg(not(all(target_family = "wasm", mln_wasm_split)))]
    {
        builder.add_layer_type::<layer::RenderFillExtrusionLayer>()
    }
}

use crate::layers::fill_extrusion::bucket::FillExtrusionStaticVertex;
use crate::layers::segments::SegmentBase;

#[must_use]
pub(crate) fn fill_extrusion_vertices() -> Vec<FillExtrusionStaticVertex> {
    vec![[1, 0], [1, 1], [0, 0], [0, 1]]
}

#[must_use]
pub(crate) fn fill_extrusion_strip_indices() -> Vec<u16> {
    // ┌──────┐
    // │ 0  1 │ Counter-Clockwise winding order.
    // │      │ Triangle 1: 0 => 2 => 1
    // │ 2  3 │ Triangle 2: 1 => 2 => 3
    // └──────┘
    vec![0, 2, 1, 3]
}

/// A segment that draws `instance_count` fill-extrusion walls as a
/// triangle strip.
#[must_use]
pub(crate) fn fill_extrusion_segment(instance_count: usize) -> SegmentBase {
    SegmentBase { instance_count, ..SegmentBase::with_lengths(0, 0, 4, 4) }
}
