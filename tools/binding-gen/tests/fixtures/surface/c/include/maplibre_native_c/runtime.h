/**
 * @file maplibre_native_c/runtime.h
 * Runtimes.
 */

#ifndef MAPLIBRE_NATIVE_C_RUNTIME_H
#define MAPLIBRE_NATIVE_C_RUNTIME_H

#include <stddef.h>
#include <stdint.h>

#include "base.h"
#include "completion.h"

#ifdef __cplusplus
extern "C" {
#endif

/** What a runtime reports about itself. */
typedef struct mln_runtime_info {
  uint32_t size;
  uint32_t map_count;
  mln_buffer_view cache_path;
  /** The runtime's cache database, as it is on disk. */
  const uint8_t* snapshot;
  size_t snapshot_size;
} mln_runtime_info;

/** A maintenance action on a runtime's cache database. */
typedef enum mln_cache_database_operation : uint32_t {
  /** Deletes the ambient cache. */
  MLN_CACHE_DATABASE_OPERATION_CLEAR = 1,
  MLN_CACHE_DATABASE_OPERATION_RESET = 4,
} mln_cache_database_operation;

/** The fields that mln_runtime_options sets. */
typedef enum mln_runtime_option_field : uint32_t {
  MLN_RUNTIME_OPTION_MAXIMUM_CACHE_SIZE = 1U << 0,
} mln_runtime_option_field;

/** A set of mln_runtime_option_field bits. */
typedef uint32_t mln_runtime_option_fields;

/** The settings of a new runtime. */
typedef struct mln_runtime_options {
  uint32_t size;
  mln_runtime_option_fields fields;
  /** The cache database's path, or none for no cache. */
  mln_buffer_view cache_path;
  mln_registry registry;
  uint64_t maximum_cache_size;
  const mln_buffer_view* tags;
  size_t tag_count;
  const uint32_t* statuses;
  size_t status_count;
  const float* stretch_x;
  size_t stretch_x_count;
} mln_runtime_options;

/**
 * Decides whether a request may go to the network.
 *
 * Lifetimes:
 * `url` stays valid until the callback returns.
 */
typedef bool (*mln_request_filter)(void* user_data, mln_buffer_view url);

/**
 * The hosts that requests may go to, which decide for a mln_request_filter
 * where a host's own code can't.
 */
typedef struct mln_request_rules {
  const mln_buffer_view* allowed_hosts;
  size_t allowed_host_count;
} mln_request_rules;

/** A request filter, for mln_runtime_set_request_filter(). */
typedef struct mln_request_handler {
  uint32_t size;
  mln_request_filter callback;
  void* user_data;
  mln_user_data_release release_user_data;
} mln_request_handler;

/** Creates a runtime. */
MLN_API mln_status mln_runtime_new(
  const mln_runtime_options* options, mln_runtime* out_runtime,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Releases the runtime once its maps are gone.
 *
 * Returns:
 * - MLN_STATUS_INVALID_STATE when the runtime still has maps.
 */
MLN_API mln_status mln_runtime_release(
  mln_runtime runtime, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Releases the runtime in the background. */
MLN_API mln_status mln_runtime_dispose(
  mln_runtime runtime, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Runs a mln_cache_database_operation on the runtime's database.
 *
 * Completes with:
 * - MLN_STATUS_UNSUPPORTED when the runtime has no
 *   mln_runtime_options.cache_path.
 */
MLN_API mln_status mln_runtime_run_cache_database_operation(
  mln_runtime runtime, mln_cache_database_operation operation,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Measures the runtime's cache database, in bytes.
 *
 * Lifetimes:
 * On success, the completion result's `value` points to one `uint64_t`, which
 * stays valid until the callback returns.
 */
MLN_API mln_status mln_runtime_get_cache_size(
  mln_runtime runtime, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Replaces the runtime's cache database with a mln_runtime_info.snapshot.
 *
 * Lifetimes:
 * The library uses `snapshot` only until the function returns.
 */
MLN_API mln_status mln_runtime_restore(
  mln_runtime runtime, const uint8_t* snapshot, size_t snapshot_size,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Names the runtime in its log messages, and shares `registry`'s plugins.
 *
 * Lifetimes:
 * The library uses `label` and `registry` only until the function returns.
 */
MLN_API mln_status mln_runtime_set_label(
  mln_runtime runtime, mln_buffer_view label, mln_registry registry,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Resets every runtime, unlike mln_logging_reset(); see mln_runtime_reset().
 */
MLN_API mln_status mln_runtime_reset(
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Releases a mln_registry. */
MLN_API void mln_registry_release(mln_registry plugins) MLN_NOEXCEPT;

/*
 * Left out, with no C form yet:
 * - mln_runtime_get_info(): no C form for a returned value that holds text,
 *   bytes or lists yet
 * - mln_runtime_read_info(): no C form for a completion with a `runtime_info`
 *   yet
 * - mln_runtime_merge_into(): no C form for a consuming receiver yet
 * - mln_runtime_set_request_filter(): `request_filter`: the C emitter doesn't
 *   generate synchronous callbacks yet
 */

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_RUNTIME_H
