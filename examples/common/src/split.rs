//! Browser Wasm lazy code-splitting for the demo app's statically linked
//! plugins and showcase scene builders.

#![expect(unsafe_code, reason = "wasm-split placeholder imports and exports for lazy demo/plugin chunks")]

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::Arc;

use mln_engine::RegistryBuilder;
use mln_engine::layer::ErasedLayerType;
use mln_engine::web::split::{LoadCallbackFn, SplitChunk, SplitLoader};
use mln_plugin::{ExprCapabilities, ExprOverloadDesc, ExprParams, ExprType, LayerPlugin};

use crate::OpeningHoursClock;

macro_rules! define_chunk_loader {
    ($mod_name:ident, $chunk_name:literal, $load_fn:ident) => {
        pub(crate) mod $mod_name {
            use super::{LoadCallbackFn, SplitChunk, SplitLoader, c_void};

            #[link(wasm_import_module = "__wasm_split_placeholder__")]
            unsafe extern "C" {
                fn $load_fn(callback: LoadCallbackFn, data: *const c_void);
            }

            unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
                LOADER.with(|loader| loader.finish(ok));
            }

            thread_local! {
                static LOADER: SplitLoader = const { SplitLoader::new($load_fn, on_loaded) };
            }

            pub(crate) fn is_loaded() -> bool {
                LOADER.with(SplitLoader::is_loaded)
            }

            pub(crate) fn preload() {
                LOADER.with(SplitLoader::preload);
            }

            pub(crate) fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
                LOADER.with(|loader| loader.ensure_loaded(done));
            }

            pub(crate) const fn chunk() -> SplitChunk {
                SplitChunk { name: $chunk_name, is_loaded, preload, ensure_loaded }
            }
        }
    };
}

macro_rules! define_lazy_layer_plugin_chunk {
    (
        mod_name: $mod_name:ident,
        chunk_name: $chunk_name:literal,
        load_fn: $load_fn:ident,
        import_fn: $import_fn:ident,
        export_name: $export_name:literal,
        build: $build_expr:expr $(,)?
    ) => {
        mod $mod_name {
            use super::{Arc, ErasedLayerType, LoadCallbackFn, SplitChunk, SplitLoader, c_void};

            #[link(wasm_import_module = "__wasm_split_placeholder__")]
            unsafe extern "C" {
                fn $load_fn(callback: LoadCallbackFn, data: *const c_void);
                fn $import_fn(call: *mut c_void);
            }

            unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
                LOADER.with(|loader| loader.finish(ok));
            }

            thread_local! {
                static LOADER: SplitLoader = const { SplitLoader::new($load_fn, on_loaded) };
            }

            fn is_loaded() -> bool {
                LOADER.with(SplitLoader::is_loaded)
            }

            fn preload() {
                LOADER.with(SplitLoader::preload);
            }

            fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
                LOADER.with(|loader| loader.ensure_loaded(done));
            }

            pub(super) const fn chunk() -> SplitChunk {
                SplitChunk { name: $chunk_name, is_loaded, preload, ensure_loaded }
            }

            struct InitCall {
                entry: Option<Arc<dyn ErasedLayerType>>,
            }

            #[unsafe(export_name = $export_name)]
            extern "C" fn split_init_export(call: *mut c_void) {
                // SAFETY: `call` points to a live `InitCall` on `init`'s stack.
                let call = unsafe { &mut *call.cast::<InitCall>() };
                call.entry = mln_engine::plugin::split_helpers::build_erased_layer_plugin($build_expr).ok();
            }

            /// # Safety
            ///
            /// Caller guarantees `is_loaded()` is true.
            pub(super) unsafe fn init() -> Option<Arc<dyn ErasedLayerType>> {
                let mut call = InitCall { entry: None };
                // SAFETY: caller guarantees this split chunk is loaded.
                unsafe { $import_fn((&raw mut call).cast::<c_void>()) };
                call.entry
            }
        }
    };
}

define_lazy_layer_plugin_chunk!(
    mod_name: gltf_chunk,
    chunk_name: "gltf",
    load_fn: __wasm_split_load_gltf,
    import_fn: __wasm_split_00gltf00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00gltf00_export_00000000000000000000000000000001",
    build: mln_gltf::GltfPlugin::new(),
);

define_lazy_layer_plugin_chunk!(
    mod_name: image_process_chunk,
    chunk_name: "image_process",
    load_fn: __wasm_split_load_image_process,
    import_fn: __wasm_split_00image_process00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00image_process00_export_00000000000000000000000000000001",
    build: mln_image_process::ImageProcessPlugin::new(),
);

define_lazy_layer_plugin_chunk!(
    mod_name: location_puck_chunk,
    chunk_name: "location_puck",
    load_fn: __wasm_split_load_location_puck,
    import_fn: __wasm_split_00location_puck00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00location_puck00_export_00000000000000000000000000000001",
    build: mln_location_puck::LocationPuckPlugin::new(),
);

define_lazy_layer_plugin_chunk!(
    mod_name: particles_chunk,
    chunk_name: "particles",
    load_fn: __wasm_split_load_particles,
    import_fn: __wasm_split_00particles00_import_00000000000000000000000000000001,
    export_name: "__wasm_split_00particles00_export_00000000000000000000000000000001",
    build: mln_particles::ParticleOverlayPlugin::new(),
);

mod space_chunk {
    use super::{Arc, ErasedLayerType, LoadCallbackFn, SplitChunk, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_space(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00space00_import_00000000000000000000000000000001(call: *mut c_void);
        fn __wasm_split_00space00_import_00000000000000000000000000000002(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_space, on_loaded) };
    }

    fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    pub(super) const fn chunk() -> SplitChunk {
        SplitChunk { name: "space", is_loaded, preload, ensure_loaded }
    }

    struct InitCall {
        entry: Option<Arc<dyn ErasedLayerType>>,
    }

    #[unsafe(export_name = "__wasm_split_00space00_export_00000000000000000000000000000001")]
    extern "C" fn split_starfield_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init_starfield`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.entry =
            mln_engine::plugin::split_helpers::build_erased_layer_plugin(mln_space::StarfieldPlugin::default()).ok();
    }

    #[unsafe(export_name = "__wasm_split_00space00_export_00000000000000000000000000000002")]
    extern "C" fn split_backdrop_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init_backdrop`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.entry =
            mln_engine::plugin::split_helpers::build_erased_layer_plugin(mln_space::BackdropPlugin::default()).ok();
    }

    pub(super) unsafe fn init_starfield() -> Option<Arc<dyn ErasedLayerType>> {
        let mut call = InitCall { entry: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe { __wasm_split_00space00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>()) };
        call.entry
    }

    pub(super) unsafe fn init_backdrop() -> Option<Arc<dyn ErasedLayerType>> {
        let mut call = InitCall { entry: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe { __wasm_split_00space00_import_00000000000000000000000000000002((&raw mut call).cast::<c_void>()) };
        call.entry
    }
}

mod debug_overlays_chunk {
    use super::{Arc, ErasedLayerType, LoadCallbackFn, SplitChunk, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_debug_overlays(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00debug_overlays00_import_00000000000000000000000000000001(call: *mut c_void);
        fn __wasm_split_00debug_overlays00_import_00000000000000000000000000000002(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_debug_overlays, on_loaded) };
    }

    fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    pub(super) const fn chunk() -> SplitChunk {
        SplitChunk { name: "debug_overlays", is_loaded, preload, ensure_loaded }
    }

    struct InitCall {
        entry: Option<Arc<dyn ErasedLayerType>>,
    }

    #[unsafe(export_name = "__wasm_split_00debug_overlays00_export_00000000000000000000000000000001")]
    extern "C" fn split_collision_boxes_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init_collision_boxes`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.entry = mln_engine::plugin::split_helpers::build_erased_layer_plugin(
            mln_debug_overlays::CollisionBoxesPlugin::new(),
        )
        .ok();
    }

    #[unsafe(export_name = "__wasm_split_00debug_overlays00_export_00000000000000000000000000000002")]
    extern "C" fn split_tile_boundaries_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init_tile_boundaries`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.entry = mln_engine::plugin::split_helpers::build_erased_layer_plugin(
            mln_debug_overlays::TileBoundariesPlugin::new(),
        )
        .ok();
    }

    pub(super) unsafe fn init_collision_boxes() -> Option<Arc<dyn ErasedLayerType>> {
        let mut call = InitCall { entry: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe {
            __wasm_split_00debug_overlays00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>());
        }
        call.entry
    }

    pub(super) unsafe fn init_tile_boundaries() -> Option<Arc<dyn ErasedLayerType>> {
        let mut call = InitCall { entry: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe {
            __wasm_split_00debug_overlays00_import_00000000000000000000000000000002((&raw mut call).cast::<c_void>());
        }
        call.entry
    }
}

mod vector_sprites_chunk {
    use mln_engine::plugin::host::SpriteProvider;

    use super::{Arc, LoadCallbackFn, SplitChunk, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_vector_sprites(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00vector_sprites00_import_00000000000000000000000000000001(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_vector_sprites, on_loaded) };
    }

    fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    pub(super) const fn chunk() -> SplitChunk {
        SplitChunk { name: "vector_sprites", is_loaded, preload, ensure_loaded }
    }

    struct InitCall {
        provider: Option<Arc<dyn SpriteProvider>>,
    }

    #[unsafe(export_name = "__wasm_split_00vector_sprites00_export_00000000000000000000000000000001")]
    extern "C" fn split_init_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.provider = Some(mln_engine::plugin::split_helpers::boxed_sprite_provider(mln_vector_sprites::Svg));
    }

    pub(super) unsafe fn init() -> Option<Arc<dyn SpriteProvider>> {
        let mut call = InitCall { provider: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe {
            __wasm_split_00vector_sprites00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>());
        }
        call.provider
    }
}

mod clip_chunk {
    use mln_engine::layer::{TransformContext, TransformEdits};
    use mln_style::error::Error;

    use super::{LoadCallbackFn, SplitChunk, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_clip(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00clip00_import_00000000000000000000000000000001(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_clip, on_loaded) };
    }

    fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    pub(super) const fn chunk() -> SplitChunk {
        SplitChunk { name: "clip", is_loaded, preload, ensure_loaded }
    }

    struct TransformCall<'a, 'b> {
        cx: &'a mut TransformContext<'b>,
        out: &'a mut TransformEdits,
        result: Option<Result<(), Error>>,
    }

    #[unsafe(export_name = "__wasm_split_00clip00_export_00000000000000000000000000000001")]
    extern "C" fn split_transform_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `TransformCall` on `run`'s stack.
        let call = unsafe { &mut *call.cast::<TransformCall<'_, '_>>() };
        call.result = Some(mln_engine::plugin::split_helpers::run_feature_transform_plugin(
            &mln_clip::ClipTransform,
            call.cx,
            call.out,
        ));
    }

    pub(super) unsafe fn run(cx: &mut TransformContext<'_>, out: &mut TransformEdits) -> Result<(), Error> {
        let mut call = TransformCall { cx, out, result: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe { __wasm_split_00clip00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>()) };
        call.result.unwrap_or_else(|| Err(Error::failed("clip transform split export returned no result")))
    }
}

mod opening_hours_chunk {
    use mln_style::expression::functions::DynamicEvaluator;

    use super::{Arc, Cell, LoadCallbackFn, OpeningHoursClock, SplitChunk, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_opening_hours(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00opening_hours00_import_00000000000000000000000000000001(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_opening_hours, on_loaded) };
        static CLOCK: Cell<Option<OpeningHoursClock>> = const { Cell::new(None) };
    }

    pub(super) fn set_clock(clock: OpeningHoursClock) {
        CLOCK.with(|cell| cell.set(Some(clock)));
    }

    fn current_clock() -> OpeningHoursClock {
        CLOCK.with(|cell| {
            let clock = cell.take();
            let cloned = clock.clone();
            cell.set(clock);
            cloned.unwrap_or_else(|| OpeningHoursClock::new(crate::DEFAULT_OPENING_HOURS_UNIX_SECONDS))
        })
    }

    fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    pub(super) const fn chunk() -> SplitChunk {
        SplitChunk { name: "opening_hours", is_loaded, preload, ensure_loaded }
    }

    struct InitCall {
        clock: OpeningHoursClock,
        evaluators: Option<Vec<Arc<dyn DynamicEvaluator>>>,
    }

    #[unsafe(export_name = "__wasm_split_00opening_hours00_export_00000000000000000000000000000001")]
    extern "C" fn split_init_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.evaluators = Some(mln_engine::plugin::split_helpers::build_expression_evaluators(
            mln_opening_hours::IsOpenNowPlugin::new(call.clock.clone()),
        ));
    }

    pub(super) unsafe fn init() -> Option<Vec<Arc<dyn DynamicEvaluator>>> {
        let mut call = InitCall { clock: current_clock(), evaluators: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe {
            __wasm_split_00opening_hours00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>());
        }
        call.evaluators
    }
}

mod regex_chunk {
    use mln_style::expression::functions::DynamicEvaluator;

    use super::{Arc, Cell, LoadCallbackFn, SplitChunk, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_regex(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00regex00_import_00000000000000000000000000000001(call: *mut c_void);
        fn __wasm_split_00regex00_import_00000000000000000000000000000002(call: *mut c_void);
    }

    unsafe extern "C" fn on_loaded(_data: *const c_void, ok: bool) {
        LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_regex, on_loaded) };
    }

    fn is_loaded() -> bool {
        LOADER.with(SplitLoader::is_loaded)
    }

    fn preload() {
        LOADER.with(SplitLoader::preload);
    }

    fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        LOADER.with(|loader| loader.ensure_loaded(done));
    }

    pub(super) const fn chunk() -> SplitChunk {
        SplitChunk { name: "regex", is_loaded, preload, ensure_loaded }
    }

    fn shared_cache() -> mln_regex::RegexCache {
        thread_local! {
            static CACHE: Cell<Option<mln_regex::RegexCache>> = const { Cell::new(None) };
        }
        CACHE.with(|cell| {
            let cache = cell.take().unwrap_or_default();
            let cloned = cache.clone();
            cell.set(Some(cache));
            cloned
        })
    }

    struct InitCall {
        evaluators: Option<Vec<Arc<dyn DynamicEvaluator>>>,
    }

    #[unsafe(export_name = "__wasm_split_00regex00_export_00000000000000000000000000000001")]
    extern "C" fn split_match_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init_match`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.evaluators = Some(mln_engine::plugin::split_helpers::build_expression_evaluators(
            mln_regex::RegexMatchPlugin::with_cache(shared_cache()),
        ));
    }

    #[unsafe(export_name = "__wasm_split_00regex00_export_00000000000000000000000000000002")]
    extern "C" fn split_replace_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `InitCall` on `init_replace`'s stack.
        let call = unsafe { &mut *call.cast::<InitCall>() };
        call.evaluators = Some(mln_engine::plugin::split_helpers::build_expression_evaluators(
            mln_regex::RegexReplacePlugin::with_cache(shared_cache()),
        ));
    }

    pub(super) unsafe fn init_match() -> Option<Vec<Arc<dyn DynamicEvaluator>>> {
        let mut call = InitCall { evaluators: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe { __wasm_split_00regex00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>()) };
        call.evaluators
    }

    pub(super) unsafe fn init_replace() -> Option<Vec<Arc<dyn DynamicEvaluator>>> {
        let mut call = InitCall { evaluators: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe { __wasm_split_00regex00_import_00000000000000000000000000000002((&raw mut call).cast::<c_void>()) };
        call.evaluators
    }
}

define_chunk_loader!(demos_loader, "demos", __wasm_split_load_demos);

pub(crate) mod demos {
    use mln_engine::plugin::host::SpriteProvider;

    use super::{Arc, SplitChunk, c_void, demos_loader};
    use crate::app::Demo;

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_00demos00_import_00000000000000000000000000000001(call: *mut c_void);
        fn __wasm_split_00demos00_import_00000000000000000000000000000002(call: *mut c_void);
    }

    pub(crate) fn is_loaded() -> bool {
        demos_loader::is_loaded()
    }

    pub(crate) fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        demos_loader::ensure_loaded(done);
    }

    pub(super) const fn chunk() -> SplitChunk {
        demos_loader::chunk()
    }

    struct CreateDemoCall<'a> {
        id: &'a str,
        demo: Option<Box<dyn Demo>>,
    }

    #[unsafe(export_name = "__wasm_split_00demos00_export_00000000000000000000000000000001")]
    extern "C" fn split_create_demo_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `CreateDemoCall` on `create_demo`'s stack.
        let call = unsafe { &mut *call.cast::<CreateDemoCall<'_>>() };
        call.demo = crate::app::demos::create_impl(call.id);
    }

    pub(crate) fn create_demo(id: &str) -> Option<Box<dyn Demo>> {
        if !is_loaded() {
            demos_loader::preload();
            return None;
        }
        let mut call = CreateDemoCall { id, demo: None };
        // SAFETY: `is_loaded()` is true and `call` matches `split_create_demo_export`'s layout.
        unsafe { __wasm_split_00demos00_import_00000000000000000000000000000001((&raw mut call).cast::<c_void>()) };
        call.demo
    }

    struct ForecastInitCall {
        provider: Option<Arc<dyn SpriteProvider>>,
    }

    #[unsafe(export_name = "__wasm_split_00demos00_export_00000000000000000000000000000002")]
    extern "C" fn split_forecast_sprites_export(call: *mut c_void) {
        // SAFETY: `call` points to a live `ForecastInitCall` on `init_forecast_sprites`'s stack.
        let call = unsafe { &mut *call.cast::<ForecastInitCall>() };
        call.provider = Some(mln_engine::plugin::split_helpers::boxed_sprite_provider(
            crate::app::forecast_sprite::ForecastSprites,
        ));
    }

    pub(super) unsafe fn init_forecast_sprites() -> Option<Arc<dyn SpriteProvider>> {
        let mut call = ForecastInitCall { provider: None };
        // SAFETY: caller guarantees `is_loaded()` is true.
        unsafe { __wasm_split_00demos00_import_00000000000000000000000000000002((&raw mut call).cast::<c_void>()) };
        call.provider
    }
}

/// Registers all showcase plugins lazily against `builder` in split browser
/// Wasm builds.
pub(crate) fn register_plugins(builder: &mut RegistryBuilder, clock: OpeningHoursClock) {
    opening_hours_chunk::set_clock(clock);

    // Layer plugins
    builder
        .add_lazy_layer_plugin(
            &mln_debug_overlays::CollisionBoxesPlugin::new().desc(),
            debug_overlays_chunk::chunk(),
            debug_overlays_chunk::init_collision_boxes,
        )
        .expect("collision-boxes registers once");
    builder
        .add_lazy_layer_plugin(
            &mln_debug_overlays::TileBoundariesPlugin::new().desc(),
            debug_overlays_chunk::chunk(),
            debug_overlays_chunk::init_tile_boundaries,
        )
        .expect("tile-boundaries registers once");
    builder
        .add_lazy_layer_plugin(
            &mln_location_puck::LocationPuckPlugin::new().desc(),
            location_puck_chunk::chunk(),
            location_puck_chunk::init,
        )
        .expect("location-puck registers once");
    builder
        .add_lazy_layer_plugin(&mln_gltf::GltfPlugin::new().desc(), gltf_chunk::chunk(), gltf_chunk::init)
        .expect("gltf registers once");
    mln_image_process::register_members(builder).expect("image-process members register once");
    builder
        .add_lazy_layer_plugin(
            &mln_image_process::ImageProcessPlugin::new().desc(),
            image_process_chunk::chunk(),
            image_process_chunk::init,
        )
        .expect("image-process registers once");
    builder
        .add_lazy_layer_plugin(
            &mln_particles::ParticleOverlayPlugin::new().desc(),
            particles_chunk::chunk(),
            particles_chunk::init,
        )
        .expect("particles registers once");
    builder
        .add_lazy_layer_plugin(
            &mln_space::StarfieldPlugin::default().desc(),
            space_chunk::chunk(),
            space_chunk::init_starfield,
        )
        .expect("starfield registers once");
    builder
        .add_lazy_layer_plugin(
            &mln_space::BackdropPlugin::default().desc(),
            space_chunk::chunk(),
            space_chunk::init_backdrop,
        )
        .expect("backdrop registers once");
    mln_clip::register_schema(builder).expect("clip schema registers once");
    builder
        .add_lazy_feature_transform_plugin(mln_clip::ClipTransform, clip_chunk::chunk(), clip_chunk::run)
        .expect("clip transform registers once");

    // Sprite plugins
    builder
        .add_lazy_sprite_provider("forecast", demos::chunk(), demos::init_forecast_sprites)
        .expect("forecast sprites register once");
    builder
        .add_lazy_sprite_provider("svg", vector_sprites_chunk::chunk(), vector_sprites_chunk::init)
        .expect("vector-sprites register once");

    // Expression plugins (tiny camera/debug stay in primary; regex & opening_hours split)
    builder.add_expression_plugin(mln_camera_scale::CameraScalePlugin::new()).expect("camera-scale registers once");
    builder
        .add_expression_plugin(mln_debug_overlays::TileDebugColorPlugin::new())
        .expect("tile-debug-color registers once");
    builder
        .add_lazy_expression_plugin(
            mln_regex::REGEX_MATCH_EXPRESSION,
            vec![ExprOverloadDesc::new(ExprParams::Fixed(vec![ExprType::String, ExprType::String]), ExprType::Boolean)],
            regex_chunk::chunk(),
            regex_chunk::init_match,
        )
        .expect("regex-match registers once");
    builder
        .add_lazy_expression_plugin(
            mln_regex::REGEX_REPLACE_EXPRESSION,
            vec![ExprOverloadDesc::new(
                ExprParams::Fixed(vec![ExprType::String, ExprType::String, ExprType::String]),
                ExprType::String,
            )],
            regex_chunk::chunk(),
            regex_chunk::init_replace,
        )
        .expect("regex-replace registers once");
    builder
        .add_lazy_expression_plugin(
            crate::IS_OPEN_NOW_EXPRESSION,
            vec![
                ExprOverloadDesc::new(ExprParams::Fixed(vec![ExprType::String]), ExprType::Boolean)
                    .with_capabilities(ExprCapabilities::HOST),
            ],
            opening_hours_chunk::chunk(),
            opening_hours_chunk::init,
        )
        .expect("is-open-now registers once");
}
