//! Browser Wasm lazy code-splitting seam for GeoJSON tiling and clustering
//! (`split_geojson.wasm`).

#![expect(unsafe_code, reason = "wasm-split placeholder imports and export entry points for lazy GeoJSON tiling")]

use std::ffi::c_void;
use std::sync::Arc;

use mln_engine::web::split::{LoadCallbackFn, SplitLoader};
use mln_style::crs::WorldMapping;
use mln_style::error::Error;
use mln_style::feature::geojson::GeoJson;
use mln_style::sources::geojson::GeoJSONOptions;

use super::{GeoJSONData, TileFeatures, create_geojson_data_in_impl, tile};

#[link(wasm_import_module = "__wasm_split_placeholder__")]
unsafe extern "C" {
    fn __wasm_split_load_geojson(callback: LoadCallbackFn, data: *const c_void);
    fn __wasm_split_00geojson00_import_00000000000000000000000000000001(call: *mut c_void);
    fn __wasm_split_00geojson00_import_00000000000000000000000000000002(call: *mut c_void);
}

unsafe extern "C" fn on_geojson_loaded(_data: *const c_void, ok: bool) {
    GEOJSON_LOADER.with(|loader| loader.finish(ok));
}

thread_local! {
    static GEOJSON_LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_geojson, on_geojson_loaded) };
}

pub(crate) fn is_loaded() -> bool {
    GEOJSON_LOADER.with(SplitLoader::is_loaded)
}

pub(crate) fn preload() {
    GEOJSON_LOADER.with(SplitLoader::preload);
}

pub(crate) fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
    GEOJSON_LOADER.with(|loader| loader.ensure_loaded(done));
}

struct CreateDataCall<'a> {
    geojson: Option<GeoJson>,
    options: &'a Arc<GeoJSONOptions>,
    world: &'a WorldMapping,
    out: Option<Result<Arc<dyn GeoJSONData>, Error>>,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn __wasm_split_00geojson00_export_00000000000000000000000000000001(call: *mut c_void) {
    // SAFETY: `create_geojson_data_in` passes a valid stack-allocated `CreateDataCall`.
    let call = unsafe { &mut *call.cast::<CreateDataCall<'_>>() };
    if let Some(geojson) = call.geojson.take() {
        call.out = Some(create_geojson_data_in_impl(geojson, call.options, call.world));
    }
}

pub(super) fn create_geojson_data_in(
    geojson: GeoJson,
    options: &Arc<GeoJSONOptions>,
    world: &WorldMapping,
) -> Result<Arc<dyn GeoJSONData>, Error> {
    if !is_loaded() {
        preload();
        return Err(Error::failed("GeoJSON tiling module is still loading"));
    }
    let mut call = CreateDataCall { geojson: Some(geojson), options, world, out: None };
    let ptr: *mut c_void = (&raw mut call).cast();
    // SAFETY: `is_loaded()` is true and `ptr` points to our live `CreateDataCall`.
    unsafe { __wasm_split_00geojson00_import_00000000000000000000000000000001(ptr) };
    call.out.unwrap_or_else(|| Err(Error::failed("GeoJSON tiling module returned no result")))
}

struct CutTileCall<'a> {
    features: &'a [mln_style::feature::Feature<f64>],
    z: u8,
    x: u32,
    y: u32,
    options: &'a tile::TileOptions,
    wrap: bool,
    clip: bool,
    out: Option<TileFeatures>,
}

#[unsafe(no_mangle)]
unsafe extern "C" fn __wasm_split_00geojson00_export_00000000000000000000000000000002(call: *mut c_void) {
    // SAFETY: `cut_tile` passes a valid stack-allocated `CutTileCall`.
    let call = unsafe { &mut *call.cast::<CutTileCall<'_>>() };
    call.out = Some(tile::cut_tile(call.features, call.z, call.x, call.y, call.options, call.wrap, call.clip));
}

pub(crate) fn cut_tile(
    features: &[mln_style::feature::Feature<f64>],
    z: u8,
    x: u32,
    y: u32,
    options: &tile::TileOptions,
    wrap: bool,
    clip: bool,
) -> TileFeatures {
    if !is_loaded() {
        preload();
        return TileFeatures::new();
    }
    let mut call = CutTileCall { features, z, x, y, options, wrap, clip, out: None };
    let ptr: *mut c_void = (&raw mut call).cast();
    // SAFETY: `is_loaded()` is true and `ptr` points to our live `CutTileCall`.
    unsafe { __wasm_split_00geojson00_import_00000000000000000000000000000002(ptr) };
    call.out.unwrap_or_default()
}
