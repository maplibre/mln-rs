/**
 * @file maplibre_native_c/plugin_module.h
 * Compiled plugins that a registry builder loads.
 */

#ifndef MAPLIBRE_NATIVE_C_PLUGIN_MODULE_H
#define MAPLIBRE_NATIVE_C_PLUGIN_MODULE_H

#include <stddef.h>
#include <stdint.h>

#include "base.h"
#include "registry.h"
#include "web.h"

#ifdef __cplusplus
extern "C" {
#endif

/** A plugin in a shared library. */
typedef struct mln_plugin_library_path_module {
  /** The library's path. */
  mln_buffer_view path;
  /**
   * The name of the plugin's entry function in the library; none for the plugin
   * ABI's default name.
   */
  mln_buffer_view symbol;
  /** The bytes that the entry function gets, as the plugin defines them. */
  const uint8_t* config;
  size_t config_size;
} mln_plugin_library_path_module;

/** A plugin's entry function in this process. */
typedef struct mln_plugin_entry_point_module {
  /** The plugin's entry function, as the plugin ABI declares it. */
  void* entry;
  /**
   * The pointer that the entry function gets. It is yours: the library never
   * frees it.
   */
  void* user_data;
  /** The bytes that the entry function gets, as the plugin defines them. */
  const uint8_t* config;
  size_t config_size;
} mln_plugin_entry_point_module;

/** A plugin's own WebAssembly module. */
typedef struct mln_plugin_web_module {
  /**
   * The plugin's `WebAssembly.Module`, with the plugin ABI's exports. The
   * library keeps its own reference to it before the load returns.
   */
  mln_web_object module;
  /**
   * The bytes that the plugin's entry function gets, as the plugin defines
   * them.
   */
  const uint8_t* config;
  size_t config_size;
} mln_plugin_web_module;

/** The kind of a mln_plugin_module. */
typedef enum mln_plugin_module_kind : uint32_t {
  /**
   * A shared library, which the library opens by its path.
   *
   * Only on Android, FreeBSD, iOS, Linux, macOS, OpenHarmony, tvOS, visionOS
   * and Windows.
   */
  MLN_PLUGIN_MODULE_KIND_LIBRARY_PATH = 1,
  /**
   * A plugin's entry function in this process. In the browser, only a plugin
   * linked into the library's own module, whose registrations run only there,
   * so that maps lay out their tiles on their own thread rather than in tile
   * workers.
   */
  MLN_PLUGIN_MODULE_KIND_ENTRY_POINT = 2,
  /**
   * A plugin's own WebAssembly module.
   *
   * Only on the web.
   */
  MLN_PLUGIN_MODULE_KIND_WEB_MODULE = 3,
} mln_plugin_module_kind;

/** The data of a mln_plugin_module, which its kind selects. */
typedef union mln_plugin_module_data {
  mln_plugin_library_path_module library_path;
  mln_plugin_entry_point_module entry_point;
  mln_plugin_web_module web_module;
} mln_plugin_module_data;

/** A compiled plugin, which mln_registry_builder_load_plugin() loads. */
typedef struct mln_plugin_module {
  uint32_t size;
  mln_plugin_module_kind kind;
  mln_plugin_module_data data;
} mln_plugin_module;

/**
 * Loads a compiled plugin: runs its entry function, which registers the
 * plugin's layer types, expression functions, projections and style members on
 * the builder. The registrations take effect only if the entry function
 * succeeds; otherwise the builder is left as it was.
 *
 * Threads:
 * Runs the entry function synchronously on the calling thread.
 *
 * Returns:
 * - MLN_STATUS_INVALID_ARGUMENT when the library path is empty, a WebAssembly
 *   module is not a `WebAssembly.Module` or lacks the plugin ABI's exports, or
 *   a registration's descriptor is invalid.
 * - MLN_STATUS_INVALID_STATE when the builder was built, or another plugin's
 *   entry function is still running on it.
 * - MLN_STATUS_UNSUPPORTED when this platform can't load the module's kind: a
 *   library path in the browser, or a WebAssembly module anywhere else.
 * - MLN_STATUS_NOT_FOUND when the library or its entry function is not found.
 * - MLN_STATUS_ALREADY_EXISTS when a registration's name is taken. The builder
 *   is left as it was.
 * - MLN_STATUS_NATIVE_ERROR when loading or instantiating the module failed, or
 *   the entry function failed.
 */
MLN_API mln_status mln_registry_builder_load_plugin(
  mln_registry_builder builder, const mln_plugin_module* plugin,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_PLUGIN_MODULE_H
