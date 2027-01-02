//! Browser Wasm lazy code-splitting runtime (`wasm_split_cli_support`).
//!
//! Only compiled when `--cfg mln_wasm_split` is set by `tools/web-build.sh`.
//! Each split chunk exposes a loader import (`__wasm_split_load_<name>`) and
//! one or more split function import/export pairs under
//! `__wasm_split_placeholder__`. `tools/wasm-split` rewrites the primary Wasm
//! module before `wasm-bindgen`, emits the secondary `.wasm` chunks and
//! `__wasm_split.js`, and patches `__indirect_function_table` when a chunk
//! instantiates against this instance's linear memory.

#![expect(unsafe_code, reason = "wasm-split linker markers and placeholder extern C imports")]

use std::cell::Cell;
use std::ffi::c_void;

// Emit the `__wasm_split_unstable` custom section marker expected by
// `wasm_split_cli_support` (format version 1, plus `CfgDebugAssertions` when
// debug assertions are enabled). The zero-sized exported `_WASM_SPLIT_MARKER_*`
// statics keep `wasm-ld` from GC'ing the section.
#[cfg(feature = "mlt")]
#[unsafe(export_name = "_WASM_SPLIT_MARKER_mln_engine_version")]
static _MARKER_VERSION: () = {
    #[used]
    #[unsafe(link_section = "__wasm_split_unstable")]
    static _SECTION: [u8; 3] = [1, 1, 1];
};

#[cfg(all(feature = "mlt", debug_assertions))]
#[unsafe(export_name = "_WASM_SPLIT_MARKER_mln_engine_debug_asserts")]
static _MARKER_DEBUG_ASSERTS: () = {
    #[used]
    #[unsafe(link_section = "__wasm_split_unstable")]
    static _SECTION: [u8; 3] = [2, 1, 1];
};

type LoadCallbackFn = unsafe extern "C" fn(*const c_void, bool);
type LoadFn = unsafe extern "C" fn(LoadCallbackFn, *const c_void);

#[derive(Default)]
enum LoadState {
    #[default]
    NotLoaded,
    Loading(Vec<Box<dyn FnOnce(bool)>>),
    Loaded,
}

struct SplitLoader {
    load: LoadFn,
    on_done: LoadCallbackFn,
    state: Cell<LoadState>,
}

impl SplitLoader {
    const fn new(load: LoadFn, on_done: LoadCallbackFn) -> Self {
        Self { load, on_done, state: Cell::new(LoadState::NotLoaded) }
    }

    fn is_loaded(&self) -> bool {
        let state = self.state.take();
        let loaded = matches!(state, LoadState::Loaded);
        self.state.set(state);
        loaded
    }

    fn preload(&self) {
        let should_start = match self.state.take() {
            LoadState::NotLoaded => {
                self.state.set(LoadState::Loading(Vec::new()));
                true
            }
            other => {
                self.state.set(other);
                false
            }
        };
        if should_start {
            // SAFETY: `__wasm_split.js` implements the loader import with this exact ABI.
            unsafe { (self.load)(self.on_done, core::ptr::null()) };
        }
    }

    fn ensure_loaded(&self, waiter: Box<dyn FnOnce(bool)>) {
        enum Step {
            Ready(Box<dyn FnOnce(bool)>),
            Wait,
            Start,
        }
        let step = match self.state.take() {
            LoadState::Loaded => {
                self.state.set(LoadState::Loaded);
                Step::Ready(waiter)
            }
            LoadState::Loading(mut waiters) => {
                waiters.push(waiter);
                self.state.set(LoadState::Loading(waiters));
                Step::Wait
            }
            LoadState::NotLoaded => {
                self.state.set(LoadState::Loading(vec![waiter]));
                Step::Start
            }
        };
        match step {
            Step::Ready(waiter) => waiter(true),
            Step::Wait => {}
            Step::Start => {
                // SAFETY: `__wasm_split.js` implements the loader import with this exact ABI.
                unsafe { (self.load)(self.on_done, core::ptr::null()) };
            }
        }
    }

    fn finish(&self, ok: bool) {
        let next = if ok { LoadState::Loaded } else { LoadState::NotLoaded };
        let waiters = match self.state.replace(next) {
            LoadState::Loading(waiters) => waiters,
            LoadState::NotLoaded | LoadState::Loaded => Vec::new(),
        };
        for waiter in waiters {
            waiter(ok);
        }
        crate::web::pump::wake();
    }
}

#[cfg(feature = "mlt")]
pub(crate) mod mlt {
    use super::{LoadCallbackFn, SplitLoader, c_void};

    #[link(wasm_import_module = "__wasm_split_placeholder__")]
    unsafe extern "C" {
        fn __wasm_split_load_mlt(callback: LoadCallbackFn, data: *const c_void);
        fn __wasm_split_00mlt00_import_00000000000000000000000000000001(call: *mut c_void);
    }

    unsafe extern "C" fn on_mlt_loaded(_data: *const c_void, ok: bool) {
        MLT_LOADER.with(|loader| loader.finish(ok));
    }

    thread_local! {
        static MLT_LOADER: SplitLoader = const { SplitLoader::new(__wasm_split_load_mlt, on_mlt_loaded) };
    }

    pub(crate) fn is_loaded() -> bool {
        MLT_LOADER.with(SplitLoader::is_loaded)
    }

    pub(crate) fn preload() {
        MLT_LOADER.with(SplitLoader::preload);
    }

    pub(crate) fn ensure_loaded(done: Box<dyn FnOnce(bool)>) {
        MLT_LOADER.with(|loader| loader.ensure_loaded(done));
    }

    /// Calls the split MLT decode entry point.
    ///
    /// # Safety
    ///
    /// `is_loaded()` must be `true`, and `call` must point to a valid
    /// `DecodeCall` expected by `__wasm_split_00mlt00_export_00000000000000000000000000000001`.
    pub(crate) unsafe fn call_decode(call: *mut c_void) {
        // SAFETY: caller guarantees the MLT split chunk is loaded and `call` matches the export's layout.
        unsafe { __wasm_split_00mlt00_import_00000000000000000000000000000001(call) };
    }
}
