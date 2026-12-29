/**
 * @file maplibre_native_c/registry.h
 * Build registries of layer types, source types, expression functions, and
 * projections for runtimes, and load compiled plugin modules.
 */

#ifndef MAPLIBRE_NATIVE_C_REGISTRY_H
#define MAPLIBRE_NATIVE_C_REGISTRY_H

#include "base.h"  // IWYU pragma: export

#ifdef __cplusplus
extern "C" {
#endif

// NOLINTBEGIN(modernize-use-using,modernize-use-trailing-return-type)

#ifndef MLN_PLUGIN_ENTRY_TYPES_DEFINED
#define MLN_PLUGIN_ENTRY_TYPES_DEFINED
/**
 * Opaque host dispatch table passed to a plugin's entry point.
 *
 * Include `maplibre_plugin_abi.h` for the full definition when authoring a
 * native plugin.
 */
typedef struct mln_plugin_host mln_plugin_host MLN_BINDING("native_only=true");

/**
 * Entry point called once by mln_registry_load_entry() to register a
 * plugin's layers, expression functions, projections, style members, or feature
 * transforms against `host`.
 */
MLN_BINDING("native_only=true;synchronous=true")
typedef mln_status (*mln_plugin_entry_fn)(
  const mln_plugin_host* host, void* user_data, mln_buffer_view config,
  mln_diagnostic* out_diagnostic
);
#endif

/** A plugin loaded directly from an in-process entry function pointer. */
typedef struct mln_plugin_entry_point_module {
  /** Plugin entry point to invoke synchronously during loading. */
  mln_plugin_entry_fn entry MLN_BINDING("required=true;kind=native_pointer");
  /** Optional opaque context pointer forwarded to `entry`. */
  void* user_data;
  /** Optional opaque configuration bytes forwarded to `entry`. */
  mln_buffer_view config MLN_BINDING("encoding=bytes");
} mln_plugin_entry_point_module;

/**
 * Invoke a linked plugin entry point synchronously. The descriptor and its
 * configuration are borrowed for this call. The host keeps the plugin code
 * loaded as long as registrations can run. For standalone modules use the
 * load_plugin RPC.
 */
MLN_BINDING("native_only=true")
MLN_API mln_status mln_registry_load_entry(
  mln_registry_builder builder, const mln_plugin_entry_point_module* plugin,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

// NOLINTEND(modernize-use-using,modernize-use-trailing-return-type)

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_REGISTRY_H
