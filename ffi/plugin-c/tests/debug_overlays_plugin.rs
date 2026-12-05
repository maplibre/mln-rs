//! End-to-end validation of `mln_debug_overlays`' layer plugins over the C
//! Plugin ABI (`mln_plugin_c`), registered through `mln_debug_overlays_register`
//! as a host that loads them would: runs
//! `crates/plugins/debug-overlays/render-tests/manifest.json` with
//! `tile_worker_codec = 0` and `tile_worker_codec = 2`, through the frame's
//! collision shapes and a source's tiles as `libmaplibre_native_c` lends
//! them.

#![expect(unsafe_code, reason = "calls the C entry point as a host would")]

use std::path::Path;

use mln_plugin_c::entry_points::mln_debug_overlays_register;
use mln_plugin_c::{RegistryBuilder, sys};

fn empty_diagnostic() -> sys::mln_diagnostic {
    sys::mln_diagnostic { size: size_of::<sys::mln_diagnostic>() as u32, message: [0; 4096] }
}

fn run_render_suite(tile_worker_codec: usize) {
    let builder = RegistryBuilder::new().expect("registry builder");
    maplibre_native_c::register_style_spec_builtins(builder.raw()).expect("register style-spec builtins");
    // SAFETY: `builder` is live and unbuilt; a null diagnostic is allowed.
    let status = unsafe { mln_debug_overlays_register(builder.raw(), std::ptr::null_mut()) };
    assert_eq!(status, sys::MLN_STATUS_OK);
    let registry = builder.build().expect("build registry");
    let extracted = maplibre_native_c::extract_registry(registry.raw()).expect("resolve registry handle");

    let package = std::env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets CARGO_MANIFEST_DIR");
    let manifest = Path::new(&package).join("../../crates/plugins/debug-overlays/render-tests/manifest.json");
    let output = tempfile::tempdir().expect("tempdir");
    let mut arguments = render_test::Arguments::new(manifest, output.path().to_path_buf());
    arguments.tile_worker_codec = tile_worker_codec;
    let summary =
        render_test::run(&arguments, Some(render_test::map::factory(extracted.registry()))).expect("render-test run");
    assert!(
        summary.passed(),
        "C-ABI debug-overlays render tests failed (tile_worker_codec={tile_worker_codec}): {:?}",
        summary.statistics
    );
    assert!(!summary.results.is_empty(), "expected debug-overlays render tests to run");
}

#[test]
#[cfg_attr(
    any(target_os = "android", target_env = "ohos"),
    ignore = "reads crates/plugins/debug-overlays' render tests, which a device's copy of this package lacks"
)]
fn debug_overlays_render_tests_via_c_plugin_abi() {
    for tile_worker_codec in [0, 2] {
        run_render_suite(tile_worker_codec);
    }
}

#[test]
fn the_entry_point_reports_a_failed_registration_and_leaves_the_builder_to_its_owner() {
    let builder = RegistryBuilder::new().expect("registry builder");
    let mut diagnostic = empty_diagnostic();
    // SAFETY: `builder` is live and unbuilt, and `diagnostic` is writable.
    let first = unsafe { mln_debug_overlays_register(builder.raw(), &raw mut diagnostic) };
    assert_eq!(first, sys::MLN_STATUS_OK);

    // SAFETY: As above.
    let second = unsafe { mln_debug_overlays_register(builder.raw(), &raw mut diagnostic) };
    assert_eq!(second, sys::MLN_STATUS_ALREADY_EXISTS);
    // SAFETY: The entry point NUL-terminates the message it writes.
    let message = unsafe { std::ffi::CStr::from_ptr(diagnostic.message.as_ptr()) };
    assert!(!message.is_empty(), "a failed registration explains itself");

    // The entry point borrowed the builder, so its owner can still build it.
    builder.build().expect("build registry");
}
