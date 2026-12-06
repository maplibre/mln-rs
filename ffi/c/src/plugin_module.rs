//! `plugin_module.h`: the compiled plugins that a registry builder loads.

use mln_ffi_runtime::api::registry::{
    PluginEntryPointModule, PluginLibraryPathModule, PluginModule, PluginWebModule, RegistryBuilder,
};
use mln_ffi_runtime::vocab::NativePointer;

use crate::error::Error;
use crate::generated::types::{
    MLN_PLUGIN_MODULE_KIND_ENTRY_POINT, MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH, MLN_PLUGIN_MODULE_KIND_WEB_MODULE,
    mln_diagnostic, mln_plugin_entry_point_module, mln_plugin_library_path_module, mln_plugin_module,
    mln_plugin_web_module, mln_registry_builder, mln_status,
};
use crate::{abi, buffer, handles};

/// Reads a caller's `mln_plugin_module`: the variant that its kind names.
///
/// # Safety
///
/// `module` is null or points to a readable `mln_plugin_module` of the size it declares, whose kind
/// names the member of its data that is initialized, with views and arrays that are valid for the
/// header's use of them.
unsafe fn read_plugin_module(module: *const mln_plugin_module) -> Result<PluginModule, Error> {
    // SAFETY: the caller's contract.
    let module = unsafe { abi::read_sized(module) }?;
    match module.kind {
        MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH => {
            // SAFETY: `kind` names the member of `data` that the caller initialized.
            let data = unsafe { module.data.library_path };
            // SAFETY: the caller's contract: its views and arrays are valid.
            let data = unsafe { decode_plugin_library_path_module(data) }?;
            Ok(PluginModule::LibraryPath(data))
        }
        MLN_PLUGIN_MODULE_KIND_ENTRY_POINT => {
            // SAFETY: `kind` names the member of `data` that the caller initialized.
            let data = unsafe { module.data.entry_point };
            // SAFETY: the caller's contract: its views and arrays are valid.
            let data = unsafe { decode_plugin_entry_point_module(data) }?;
            Ok(PluginModule::EntryPoint(data))
        }
        MLN_PLUGIN_MODULE_KIND_WEB_MODULE => {
            // SAFETY: `kind` names the member of `data` that the caller initialized.
            let data = unsafe { module.data.web_module };
            // SAFETY: the caller's contract: its views and arrays are valid.
            let data = unsafe { decode_plugin_web_module(data) }?;
            Ok(PluginModule::WebModule(data))
        }
        kind => Err(abi::unknown(kind, "mln_plugin_module.kind")),
    }
}

/// Decodes a caller's `mln_plugin_library_path_module`.
///
/// # Safety
///
/// The views and arrays of `value` are valid for the header's use of them.
unsafe fn decode_plugin_library_path_module(
    value: mln_plugin_library_path_module,
) -> Result<PluginLibraryPathModule, Error> {
    // SAFETY: the caller's view.
    let path = unsafe { buffer::text(value.path, "mln_plugin_library_path_module.path") }?.to_owned();
    // SAFETY: the caller's view.
    let symbol = unsafe { buffer::text(value.symbol, "mln_plugin_library_path_module.symbol") }?;
    // SAFETY: the caller's array.
    let config = unsafe {
        buffer::items(
            value.config,
            value.config_size,
            ("mln_plugin_library_path_module.config", "mln_plugin_library_path_module.config_size"),
        )
    }?
    .to_vec();
    Ok(PluginLibraryPathModule { path, symbol: (!symbol.is_empty()).then(|| symbol.to_owned()), config })
}

/// Decodes a caller's `mln_plugin_entry_point_module`.
///
/// # Safety
///
/// The views and arrays of `value` are valid for the header's use of them.
unsafe fn decode_plugin_entry_point_module(
    value: mln_plugin_entry_point_module,
) -> Result<PluginEntryPointModule, Error> {
    let entry = abi::native_pointer(value.entry, "mln_plugin_entry_point_module.entry")?;
    // SAFETY: the caller's array.
    let config = unsafe {
        buffer::items(
            value.config,
            value.config_size,
            ("mln_plugin_entry_point_module.config", "mln_plugin_entry_point_module.config_size"),
        )
    }?
    .to_vec();
    Ok(PluginEntryPointModule { entry, user_data: NativePointer::new(value.user_data), config })
}

/// Decodes a caller's `mln_plugin_web_module`.
///
/// # Safety
///
/// The views and arrays of `value` are valid for the header's use of them.
unsafe fn decode_plugin_web_module(value: mln_plugin_web_module) -> Result<PluginWebModule, Error> {
    let module = abi::web_object(value.module, "mln_plugin_web_module.module")?;
    // SAFETY: the caller's array.
    let config = unsafe {
        buffer::items(
            value.config,
            value.config_size,
            ("mln_plugin_web_module.config", "mln_plugin_web_module.config_size"),
        )
    }?
    .to_vec();
    Ok(PluginWebModule { module, config })
}

/// Loads a compiled plugin: runs its entry function, which registers the plugin's layer types,
/// expression functions, projections and style members on the builder. The registrations take
/// effect only if the entry function succeeds; otherwise the builder is left as it was.
///
/// # Safety
///
/// `plugin` and `out_diagnostic` are null or valid for the header's use of them.
#[unsafe(no_mangle)]
pub(crate) unsafe extern "C" fn mln_registry_builder_load_plugin(
    builder: mln_registry_builder,
    plugin: *const mln_plugin_module,
    out_diagnostic: *mut mln_diagnostic,
) -> mln_status {
    export!(out_diagnostic, {
        let builder = handles::resolve::<RegistryBuilder>(builder)?;
        // SAFETY: the caller's contract.
        let plugin = unsafe { read_plugin_module(plugin) }?;
        builder.load_plugin(plugin)?;
        Ok(())
    })
}
