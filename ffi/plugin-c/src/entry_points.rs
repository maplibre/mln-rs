//! Registration functions for the plugins that mln-rs ships, which a host calls with its registry
//! builder when it loads this crate as a library (`cargo rustc --crate-type cdylib` or `staticlib`)
//! built with the plugin's feature.
//!
//! Each one is `mln_status <name>(mln_registry_builder builder, mln_diagnostic* out_diagnostic)`:
//! it registers its plugins on the host's builder and returns `MLN_STATUS_OK`, or returns the first
//! failure's status with its message in `out_diagnostic`, which may be null.

use std::panic::{AssertUnwindSafe, catch_unwind};

use mln_plugin::Result;

use crate::convert::{status_to_raw, write_diagnostic};
use crate::{RegistryBuilder, sys};

/// Registers `mln_debug_overlays`' plugins on `builder`: the `org.maplibre.collision-boxes` and
/// `org.maplibre.tile-boundaries` layer types and the `org.maplibre.tile-debug-color` expression.
///
/// # Safety
///
/// `builder` must be a live, unbuilt registry builder, and `out_diagnostic` null or valid for
/// writes.
#[cfg(feature = "debug-overlays")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn mln_debug_overlays_register(
    builder: sys::mln_registry_builder,
    out_diagnostic: *mut sys::mln_diagnostic,
) -> sys::mln_status {
    use mln_debug_overlays::{CollisionBoxesPlugin, TileBoundariesPlugin, TileDebugColorPlugin};

    // SAFETY: The caller passes a live builder.
    unsafe {
        register(builder, out_diagnostic, |builder| {
            builder.register_layer(CollisionBoxesPlugin::new())?;
            builder.register_layer(TileBoundariesPlugin::new())?;
            builder.register_expression(TileDebugColorPlugin::new())?;
            Ok(())
        })
    }
}

/// Runs `add` on the host's `builder` and reports its result, or a panic, as a C status.
///
/// # Safety
///
/// `builder` must be a live registry builder, and `out_diagnostic` null or valid for writes.
#[cfg_attr(not(feature = "debug-overlays"), expect(dead_code, reason = "used by each plugin's feature"))]
unsafe fn register(
    builder: sys::mln_registry_builder,
    out_diagnostic: *mut sys::mln_diagnostic,
    add: impl FnOnce(&mut RegistryBuilder) -> Result<()>,
) -> sys::mln_status {
    // SAFETY: The caller passes a live builder, which the host releases.
    let mut builder = unsafe { RegistryBuilder::from_raw(builder) };
    match catch_unwind(AssertUnwindSafe(|| add(&mut builder))) {
        Ok(Ok(())) => sys::MLN_STATUS_OK,
        Ok(Err(error)) => {
            write_diagnostic(out_diagnostic, &error.message);
            status_to_raw(error.status)
        }
        Err(_) => {
            write_diagnostic(out_diagnostic, "a plugin panicked while registering");
            sys::MLN_STATUS_NATIVE_ERROR
        }
    }
}
