//! `registry.h`: the C handles of registry builders and registries, which
//! the plugin headers' registrations take too.

use std::any::Any;
use std::sync::Arc;

use mln_engine::RegistryBuilder as Registrations;
use mln_ffi_runtime::api::registry::{Registry, RegistryBuilder};

use crate::error::Error;
use crate::generated::types::mln_registry_builder;
use crate::handles::{self, CObject, HandleKind, HandleTable};

static BUILDERS: HandleTable<RegistryBuilder> = HandleTable::new(HandleKind::RegistryBuilder);
static REGISTRIES: HandleTable<Registry> = HandleTable::new(HandleKind::Registry);

impl CObject for RegistryBuilder {
    type Entry = Self;

    fn table() -> &'static HandleTable<Self> {
        &BUILDERS
    }

    fn object(entry: &Self) -> Self {
        entry.clone()
    }

    fn adopt(object: Self) -> Result<Self, Error> {
        Ok(object)
    }
}

impl CObject for Registry {
    type Entry = Self;

    fn table() -> &'static HandleTable<Self> {
        &REGISTRIES
    }

    fn object(entry: &Self) -> Self {
        entry.clone()
    }

    fn adopt(object: Self) -> Result<Self, Error> {
        Ok(object)
    }
}

/// Runs `f` on the registrations of the builder that `handle` names,
/// failing with `MLN_STATUS_INVALID_STATE` once it was built.
pub(crate) fn with_builder<R>(
    handle: mln_registry_builder,
    f: impl FnOnce(&mut Registrations) -> Result<R, Error>,
) -> Result<R, Error> {
    with_builder_and_keep_alive(handle, |builder, _| f(builder))
}

/// Runs `f` on the registrations of the builder that `handle` names and on
/// what its registry will keep alive, failing with
/// `MLN_STATUS_INVALID_STATE` once it was built.
pub(crate) fn with_builder_and_keep_alive<R>(
    handle: mln_registry_builder,
    f: impl FnOnce(&mut Registrations, &mut Vec<Arc<dyn Any + Send + Sync>>) -> Result<R, Error>,
) -> Result<R, Error> {
    handles::resolve::<RegistryBuilder>(handle)?.with_builder(f)
}

/// Registers only the MapLibre Style Spec built-ins, without the bundled
/// layer plugins, for in-repo C plugin ABI tests that register a bundled
/// plugin through `plugin_layer.h` instead.
pub(crate) fn register_style_spec_builtins(builder: mln_registry_builder) -> Result<(), Error> {
    Ok(handles::resolve::<RegistryBuilder>(builder)?.register_style_spec_builtins()?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::exports::registry::{
        mln_registry_builder_build, mln_registry_builder_create, mln_registry_builder_register_builtins,
        mln_registry_builder_release, mln_registry_release,
    };
    use crate::exports::runtime::mln_runtime_create;
    use crate::generated::types::{
        MLN_STATUS_ALREADY_EXISTS, MLN_STATUS_INVALID_ARGUMENT, MLN_STATUS_INVALID_STATE, MLN_STATUS_OK,
        mln_buffer_view, mln_diagnostic, mln_runtime, mln_runtime_options,
    };
    use crate::runtime::tests as runtime_tests;

    const NO_DIAG: *mut mln_diagnostic = core::ptr::null_mut();

    #[test]
    fn builder_lifecycle_and_error_atomicity() {
        let mut builder = handles::NULL;
        // Null out-handle rejected.
        // SAFETY: intentionally passing null out pointer for validation test.
        assert_eq!(unsafe { mln_registry_builder_create(core::ptr::null_mut(), NO_DIAG) }, MLN_STATUS_INVALID_ARGUMENT);

        // Create builder.
        // SAFETY: valid out-handle initialized to MLN_HANDLE_NULL.
        assert_eq!(unsafe { mln_registry_builder_create(&raw mut builder, NO_DIAG) }, MLN_STATUS_OK);
        assert_ne!(builder, handles::NULL);

        // Non-null initial out-handle rejected.
        let mut already_set = builder;
        // SAFETY: valid pointer holding non-null handle.
        assert_eq!(unsafe { mln_registry_builder_create(&raw mut already_set, NO_DIAG) }, MLN_STATUS_INVALID_ARGUMENT);

        // Register built-ins once succeeds; second call fails with ALREADY_EXISTS.
        // SAFETY: live builder handle.
        assert_eq!(unsafe { mln_registry_builder_register_builtins(builder, NO_DIAG) }, MLN_STATUS_OK);
        // SAFETY: live builder handle.
        assert_eq!(unsafe { mln_registry_builder_register_builtins(builder, NO_DIAG) }, MLN_STATUS_ALREADY_EXISTS);

        // Built-ins include the style-spec layer and source types and bundled plugins.
        with_builder(builder, |inner| {
            assert!(inner.has_layer_type("fill"));
            assert!(inner.has_layer_type(mln_location_puck::LAYER_TYPE));
            assert!(inner.has_source_type("vector"));
            Ok(())
        })
        .unwrap();

        // Build with null out_registry fails and leaves builder intact.
        // SAFETY: intentionally passing null out pointer for validation test.
        assert_eq!(
            unsafe { mln_registry_builder_build(builder, core::ptr::null_mut(), NO_DIAG) },
            MLN_STATUS_INVALID_ARGUMENT
        );

        // Subsequent build succeeds.
        let mut reg = handles::NULL;
        // SAFETY: valid out-handle initialized to MLN_HANDLE_NULL.
        assert_eq!(unsafe { mln_registry_builder_build(builder, &raw mut reg, NO_DIAG) }, MLN_STATUS_OK);
        assert_ne!(reg, handles::NULL);

        // Builder stays in handle table after build(), returning INVALID_STATE on further operations.
        // SAFETY: live (built) builder handle.
        assert_eq!(unsafe { mln_registry_builder_register_builtins(builder, NO_DIAG) }, MLN_STATUS_INVALID_STATE);
        let mut reg2 = handles::NULL;
        // SAFETY: live (built) builder handle.
        assert_eq!(unsafe { mln_registry_builder_build(builder, &raw mut reg2, NO_DIAG) }, MLN_STATUS_INVALID_STATE);
        assert_eq!(reg2, handles::NULL);
        assert!(with_builder(builder, |_| Ok(())).is_err());

        // Release both handles; repeated release is harmless.
        mln_registry_builder_release(builder);
        mln_registry_builder_release(builder);
        mln_registry_release(reg);
        mln_registry_release(reg);
    }

    #[test]
    fn register_builtins_precheck_leaves_builder_unchanged_on_collision() {
        unsafe extern "C" fn noop_fetch(
            _: *mut core::ffi::c_void,
            _: *const crate::generated::types::mln_plugin_tile_fetch_info,
            req: crate::generated::types::mln_tile_request,
        ) {
            crate::exports::plugin_source::mln_tile_request_release(req);
        }

        let mut builder = handles::NULL;
        // SAFETY: valid out-handle initialized to MLN_HANDLE_NULL.
        assert_eq!(unsafe { mln_registry_builder_create(&raw mut builder, NO_DIAG) }, MLN_STATUS_OK);

        // Register a colliding built-in source ("vector") via the plugin API first.
        // SAFETY: plain-old-data C structs.
        let mut opts: crate::generated::types::mln_plugin_source_type_options = unsafe { core::mem::zeroed() };
        opts.size = size_of::<crate::generated::types::mln_plugin_source_type_options>() as u32;
        opts.name = mln_buffer_view { data: b"vector".as_ptr().cast(), size: 6 };
        opts.kind.kind = crate::generated::types::MLN_PLUGIN_SOURCE_KIND_GEOMETRY;
        // SAFETY: plain-old-data C struct.
        let mut handler: crate::generated::types::mln_plugin_source_handler = unsafe { core::mem::zeroed() };
        handler.size = size_of::<crate::generated::types::mln_plugin_source_handler>() as u32;
        handler.callback = Some(noop_fetch);
        // SAFETY: local options, handler, and live builder.
        assert_eq!(
            unsafe {
                crate::exports::plugin_source::mln_registry_builder_register_source_type(
                    builder,
                    &raw const opts,
                    &raw const handler,
                    NO_DIAG,
                )
            },
            MLN_STATUS_OK
        );

        // register_builtins must reject with ALREADY_EXISTS without adding "fill", "org.maplibre.location-puck", or "geojson".
        // SAFETY: live builder handle.
        assert_eq!(unsafe { mln_registry_builder_register_builtins(builder, NO_DIAG) }, MLN_STATUS_ALREADY_EXISTS);
        with_builder(builder, |inner| {
            assert!(inner.has_source_type("vector"));
            assert!(!inner.has_layer_type("fill"));
            assert!(!inner.has_layer_type(mln_location_puck::LAYER_TYPE));
            assert!(!inner.has_source_type("geojson"));
            Ok(())
        })
        .unwrap();

        mln_registry_builder_release(builder);
    }

    #[test]
    fn runtime_create_accepts_custom_registry_and_survives_registry_release() {
        let mut builder = handles::NULL;
        let mut reg = handles::NULL;
        // SAFETY: valid out-handles initialized to MLN_HANDLE_NULL.
        unsafe {
            assert_eq!(mln_registry_builder_create(&raw mut builder, NO_DIAG), MLN_STATUS_OK);
            assert_eq!(mln_registry_builder_register_builtins(builder, NO_DIAG), MLN_STATUS_OK);
            assert_eq!(mln_registry_builder_build(builder, &raw mut reg, NO_DIAG), MLN_STATUS_OK);
            mln_registry_builder_release(builder);
        }

        let options = mln_runtime_options {
            size: size_of::<mln_runtime_options>() as u32,
            asset_path: mln_buffer_view { data: core::ptr::null(), size: 0 },
            cache_path: mln_buffer_view { data: core::ptr::null(), size: 0 },
            registry: reg,
            user_agent: mln_buffer_view { data: core::ptr::null(), size: 0 },
        };
        let mut runtime: mln_runtime = handles::NULL;
        // SAFETY: valid options and out-handle.
        assert_eq!(unsafe { mln_runtime_create(&raw const options, &raw mut runtime, NO_DIAG) }, MLN_STATUS_OK);
        assert_ne!(runtime, handles::NULL);

        // Releasing the registry handle does not tear down the running runtime.
        mln_registry_release(reg);

        // Creating another runtime with the released registry handle fails.
        let mut runtime2: mln_runtime = handles::NULL;
        // SAFETY: valid options referencing a released registry handle.
        assert_ne!(unsafe { mln_runtime_create(&raw const options, &raw mut runtime2, NO_DIAG) }, MLN_STATUS_OK);
        assert_eq!(runtime2, handles::NULL);

        runtime_tests::release(runtime);
    }
}
