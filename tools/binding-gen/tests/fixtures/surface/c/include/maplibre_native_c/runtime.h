/**
 * @file maplibre_native_c/runtime.h
 * Runtimes.
 */

#ifndef MAPLIBRE_NATIVE_C_RUNTIME_H
#define MAPLIBRE_NATIVE_C_RUNTIME_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "base.h"
#include "completion.h"
#include "values.h"
#include "wake.h"

#ifdef __cplusplus
extern "C" {
#endif

/** The most zoom levels that mln_zoom_levels holds. */
#define MLN_MAX_ZOOM_LEVELS 8u

/** What a runtime reports about itself. */
typedef struct mln_runtime_info {
  uint32_t size;
  uint32_t map_count;
  mln_buffer_view cache_path;
  /** The runtime's cache database, as it is on disk. */
  const uint8_t* snapshot;
  size_t snapshot_size;
} mln_runtime_info;

/** An offline region of a runtime's cache database. */
typedef struct mln_region {
  uint32_t size;
  int64_t id;
  mln_buffer_view name;
} mln_region;

/**
 * A list of mln_region that the library lends.
 *
 * Step through `items` by `item_size` bytes, as MLN_STRIDED_AT() does: a newer
 * library's items can be larger than the mln_region in these headers.
 */
typedef struct mln_region_list {
  uint32_t size;
  uint32_t item_size;
  const mln_region* items;
  size_t count;
} mln_region_list;

/** The regions that one download fetched. */
typedef struct mln_region_batch {
  const mln_region* regions;
  size_t region_count;
  uint32_t region_size;
} mln_region_batch;

/** The zoom levels that a runtime downloads, at most MLN_MAX_ZOOM_LEVELS. */
typedef struct mln_zoom_levels {
  uint16_t levels[MLN_MAX_ZOOM_LEVELS];
  size_t level_count;
} mln_zoom_levels;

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
 * On a status other than MLN_STATUS_OK, the library ignores `out_result`: the
 * answer is false.
 *
 * Lifetimes:
 * `url` and `out_result` stay valid until the callback returns.
 */
typedef mln_status (*mln_request_filter)(
  void* user_data, mln_buffer_view url, bool* out_result
);

/**
 * A request filter, for mln_runtime_set_request_filter().
 *
 * Set `callback`, or leave it null and set the rules that follow
 * `release_user_data`, which stand in for a mln_request_filter and carry no
 * user data. A registration with a callback ignores the rules.
 */
typedef struct mln_request_handler {
  uint32_t size;
  mln_request_filter callback;
  void* user_data;
  mln_user_data_release release_user_data;
  const mln_buffer_view* allowed_hosts;
  size_t allowed_host_count;
} mln_request_handler;

/**
 * Picks a tile's priority, which only a host that can run its code on a library
 * thread gives.
 *
 * On a status other than MLN_STATUS_OK, the library ignores `out_result`: the
 * answer is zero.
 *
 * Lifetimes:
 * `url` and `out_result` stay valid until the callback returns.
 */
typedef mln_status (*mln_priority_picker)(
  void* user_data, mln_buffer_view url, uint32_t* out_result
);

/** A priority picker, for mln_prefetch_options.picker. */
typedef struct mln_priority_picking {
  uint32_t size;
  mln_priority_picker callback;
  void* user_data;
  mln_user_data_release release_user_data;
} mln_priority_picking;

/** The fields that mln_prefetch_options sets. */
typedef enum mln_prefetch_option_field : uint32_t {
  /** The most tiles to prefetch. */
  MLN_PREFETCH_OPTION_LIMIT = 1U << 0,
} mln_prefetch_option_field;

/** A set of mln_prefetch_option_field bits. */
typedef uint32_t mln_prefetch_option_fields;

/** How a runtime prefetches tiles. */
typedef struct mln_prefetch_options {
  uint32_t size;
  mln_prefetch_option_fields fields;
  /**
   * What picks each tile's priority, or none for the order of requests.
   *
   * Null for none.
   */
  const mln_priority_picking* picker;
  /** The most tiles to prefetch. */
  uint32_t limit;
} mln_prefetch_options;

/** The fields that mln_watch_options sets. */
typedef enum mln_watch_option_field : uint32_t {
  /** The least time between two calls, in milliseconds. */
  MLN_WATCH_OPTION_INTERVAL = 1U << 0,
} mln_watch_option_field;

/** A set of mln_watch_option_field bits. */
typedef uint32_t mln_watch_option_fields;

/** How a runtime tells its host that its cache changed. */
typedef struct mln_watch_options {
  uint32_t size;
  mln_watch_option_fields fields;
  /** What the runtime calls once the cache changes. */
  mln_wake wake;
  /** The least time between two calls, in milliseconds. */
  uint32_t interval;
} mln_watch_options;

/** A header of a request. */
typedef struct mln_request_header {
  mln_buffer_view name;
  mln_buffer_view value;
} mln_request_header;

/**
 * The answer that a mln_header_source fills with
 * mln_header_source_response_push().
 *
 * The library makes each one, for one call of the callback.
 */
typedef struct mln_header_source_response mln_header_source_response;

/**
 * Adds a copy of `item` to the answer of the mln_header_source that received
 * `out_response`.
 *
 * Returns:
 * - MLN_STATUS_INVALID_STATE when that callback has returned.
 */
MLN_API mln_status mln_header_source_response_push(
  mln_header_source_response* response, const mln_request_header* item,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Adds headers to a request before it goes out.
 *
 * On a status other than MLN_STATUS_OK, the library ignores `out_response`: the
 * answer has no items.
 *
 * Lifetimes:
 * `url` and `out_response` stay valid until the callback returns.
 */
typedef mln_status (*mln_header_source)(
  void* user_data, mln_buffer_view url, mln_header_source_response* out_response
);

/**
 * A header source, for mln_runtime_set_header_source().
 *
 * Set `callback`, or leave it null and set the rules that follow
 * `release_user_data`, which stand in for a mln_header_source and carry no user
 * data. A registration with a callback ignores the rules.
 */
typedef struct mln_header_sourcing {
  uint32_t size;
  mln_header_source callback;
  void* user_data;
  mln_user_data_release release_user_data;
  /** The headers, in order. */
  const mln_request_header* headers;
  size_t header_count;
} mln_header_sourcing;

/**
 * The answer that a mln_url_rewriter fills with
 * mln_url_rewriter_response_set().
 *
 * The library makes each one, for one call of the callback.
 */
typedef struct mln_url_rewriter_response mln_url_rewriter_response;

/**
 * Answers the mln_url_rewriter that received `out_response` with a copy of
 * `value`, in place of an earlier answer.
 *
 * Returns:
 * - MLN_STATUS_INVALID_STATE when that callback has returned.
 */
MLN_API mln_status mln_url_rewriter_response_set(
  mln_url_rewriter_response* response, mln_buffer_view value,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Rewrites a request's URL before it goes out.
 *
 * On a status other than MLN_STATUS_OK, the library ignores `out_response`: the
 * answer is the result's default.
 *
 * Lifetimes:
 * `url` and `out_response` stay valid until the callback returns.
 */
typedef mln_status (*mln_url_rewriter)(
  void* user_data, mln_buffer_view url, mln_url_rewriter_response* out_response
);

/** A query parameter that a mln_rewrite_rule adds to a URL. */
typedef struct mln_query_parameter {
  mln_buffer_view name;
  mln_buffer_view value;
} mln_query_parameter;

/** Query parameters to add to the URLs that start with a prefix. */
typedef struct mln_rewrite_rule {
  uint32_t size;
  /// The start of the URLs to rewrite, as `https://example.com/` covers
  /// `https://example.com/*`.
  mln_buffer_view prefix;
  /** The parameters, in order. */
  const mln_query_parameter* parameters;
  size_t parameter_count;
} mln_rewrite_rule;

/**
 * A URL rewriter, for mln_runtime_set_url_rewriter().
 *
 * Set `callback`, or leave it null and set the rules that follow
 * `release_user_data`, which stand in for a mln_url_rewriter and carry no user
 * data. A registration with a callback ignores the rules.
 */
typedef struct mln_url_rewriting {
  uint32_t size;
  mln_url_rewriter callback;
  void* user_data;
  mln_user_data_release release_user_data;
  const mln_rewrite_rule* rules;
  size_t rule_count;
  uint32_t rule_size;
} mln_url_rewriting;

/** What a mln_request_callback learns of a request. */
typedef struct mln_request_info {
  mln_buffer_view url;
  /** The zoom levels that the runtime downloads. */
  mln_zoom_levels levels;
} mln_request_info;

/**
 * Asks about each request before it goes out.
 *
 * Lifetimes:
 * `source` stays valid until the callback returns.
 *
 * What `info` points to stays valid until the callback returns.
 *
 * `question` is a new handle, which the callback owns and releases with
 * mln_request_question_release().
 */
typedef void (*mln_request_callback)(
  void* user_data, mln_request_info info, mln_request_question question,
  mln_runtime source
);

/**
 * A runtime's request questioner, for mln_runtime_set_request_callback(), whose
 * callback is none to stop asking.
 *
 * Leave `callback` null for none, which carries no user data or queue.
 */
typedef struct mln_request_questioner {
  uint32_t size;
  mln_request_callback callback;
  void* user_data;
  mln_user_data_release release_user_data;
  mln_delivery_queue queue;
} mln_request_questioner;

/** Something that happened to a runtime. */
typedef struct mln_runtime_event {
  /** The id of the region that the event concerns. */
  int64_t region;
  mln_buffer_view message;
  /** The zoom levels that the region downloads. */
  mln_zoom_levels levels;
} mln_runtime_event;

/**
 * A list of mln_runtime_event that the library lends.
 *
 * Step through `items` by `item_size` bytes, as MLN_STRIDED_AT() does: a newer
 * library's items can be larger than the mln_runtime_event in these headers.
 */
typedef struct mln_runtime_event_list {
  uint32_t size;
  uint32_t item_size;
  const mln_runtime_event* items;
  size_t count;
} mln_runtime_event_list;

/**
 * Receives a runtime's events, each batch in the order they happened.
 *
 * Lifetimes:
 * `events` stays valid until the callback returns.
 */
typedef void (*mln_runtime_event_callback)(
  void* user_data, const mln_runtime_event_list* events
);

/** A runtime's event handler, for mln_runtime_set_event_handler(). */
typedef struct mln_runtime_event_handler {
  uint32_t size;
  mln_runtime_event_callback callback;
  void* user_data;
  mln_user_data_release release_user_data;
  mln_delivery_queue queue;
} mln_runtime_event_handler;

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
 * Reads the runtime's info; see mln_runtime_dispose().
 *
 * Lifetimes:
 * What `out_info` points to stays valid until this thread's next call of this
 * function with the same `runtime`, or until `runtime` is released; calls on
 * other threads leave it alone.
 */
MLN_API mln_status mln_runtime_get_info(
  mln_runtime runtime, mln_runtime_info* out_info,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads the runtime's info once its pending commands have run.
 *
 * Completes with:
 * - MLN_STATUS_CANCELLED when the runtime is released first.
 *
 * Lifetimes:
 * On success, the completion result's `value` points to one `mln_runtime_info`,
 * which stays valid, with what it points to, until the callback returns.
 */
MLN_API mln_status mln_runtime_read_info(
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
 * Hands the runtime's maps to `other` and releases the runtime.
 *
 * Lifetimes:
 * The function retires `runtime` and `other` whatever it returns.
 */
MLN_API mln_status mln_runtime_merge_into(
  mln_runtime runtime, mln_runtime other, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Opens a view of the runtime's cache database.
 *
 * Lifetimes:
 * On success, `out_view` is a new handle, which the caller releases with
 * mln_runtime_cache_view_end().
 */
MLN_API mln_status mln_runtime_begin_cache_view(
  mln_runtime runtime, mln_cache_view* out_view, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Takes over `registry`'s plugins, if there is one.
 *
 * Lifetimes:
 * The function retires `registry` whatever it returns.
 */
MLN_API mln_status mln_runtime_take(
  mln_runtime runtime, mln_registry registry, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Creates a map on `surface`, a union of another module.
 *
 * Lifetimes:
 * On success, `out_map` is a new handle, which the caller releases with
 * mln_map_release().
 */
MLN_API mln_status mln_runtime_create_map(
  mln_runtime runtime, const mln_surface* surface, mln_map* out_map,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Resets every runtime, unlike mln_logging_reset(); see mln_runtime_reset().
 */
MLN_API mln_status mln_runtime_reset(
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Filters the runtime's requests. */
MLN_API mln_status mln_runtime_set_request_filter(
  mln_runtime runtime, const mln_request_handler* handler,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Adds headers to the runtime's requests. */
MLN_API mln_status mln_runtime_set_header_source(
  mln_runtime runtime, const mln_header_sourcing* source,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Prefetches tiles as mln_prefetch_options say. */
MLN_API mln_status mln_runtime_prefetch(
  mln_runtime runtime, const mln_prefetch_options* options,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Watches the runtime's cache as mln_watch_options say. */
MLN_API mln_status mln_runtime_watch(
  mln_runtime runtime, const mln_watch_options* options,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Rewrites the URLs of the runtime's requests. */
MLN_API mln_status mln_runtime_set_url_rewriter(
  mln_runtime runtime, const mln_url_rewriting* rewriting,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Stops the request. */
MLN_API mln_status mln_request_question_block(
  mln_request_question question, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Asks about each of the runtime's requests. */
MLN_API mln_status mln_runtime_set_request_callback(
  mln_runtime runtime, const mln_request_questioner* questioner,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Sends the runtime's events to a handler.
 *
 * Lifetimes:
 * `completion` may be null when the caller doesn't need the result.
 */
MLN_API mln_status mln_runtime_set_event_handler(
  mln_runtime runtime, const mln_runtime_event_handler* handler,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Stops sending the runtime's events.
 *
 * Lifetimes:
 * `completion` may be null when the caller doesn't need the result.
 */
MLN_API mln_status mln_runtime_clear_event_handler(
  mln_runtime runtime, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Limits the runtime's cache database to `bytes`.
 *
 * Lifetimes:
 * `completion` may be null when the caller doesn't need the result.
 */
MLN_API mln_status mln_runtime_set_cache_limit(
  mln_runtime runtime, uint64_t bytes, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Finds the region named `name`, if there is one.
 *
 * Lifetimes:
 * The library uses `name` only until the function returns.
 *
 * On success, the completion result's `value` points to one `mln_region`, or
 * none with a `value_count` of 0, which stays valid, with what it points to,
 * until the callback returns.
 */
MLN_API mln_status mln_runtime_find_region(
  mln_runtime runtime, mln_buffer_view name, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Lists the runtime's regions once its pending commands have run.
 *
 * Lifetimes:
 * On success, the completion result's `value` points to `value_count`
 * `mln_region` items, each `value_size` bytes apart, which stay valid, with
 * what they point to, until the callback returns.
 */
MLN_API mln_status mln_runtime_list_regions(
  mln_runtime runtime, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Reads the runtime's settings, as JSON.
 *
 * Lifetimes:
 * On success, the completion result's `value` points to one `mln_buffer_view`,
 * which stays valid, with what it points to, until the callback returns.
 */
MLN_API mln_status mln_runtime_read_settings(
  mln_runtime runtime, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * The regions that the runtime knows of now.
 *
 * Lifetimes:
 * What `out_regions` points to stays valid until this thread's next call of
 * this function with the same `runtime`, or until `runtime` is released; calls
 * on other threads leave it alone.
 */
MLN_API mln_status mln_runtime_regions(
  mln_runtime runtime, mln_region_list* out_regions,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * The regions that the runtime's last download fetched.
 *
 * Lifetimes:
 * What `out_batch` points to stays valid until this thread's next call of this
 * function with the same `runtime`, or until `runtime` is released; calls on
 * other threads leave it alone.
 */
MLN_API mln_status mln_runtime_get_last_batch(
  mln_runtime runtime, mln_region_batch* out_batch,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** The zoom levels that the runtime downloads. */
MLN_API mln_status mln_runtime_get_zoom_levels(
  mln_runtime runtime, mln_zoom_levels* out_levels,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Downloads `levels` from now on. */
MLN_API mln_status mln_runtime_download_zoom_levels(
  mln_runtime runtime, mln_zoom_levels levels, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * The size of each region of `ids` in the cache database, in bytes.
 *
 * Lifetimes:
 * The library uses `ids` only until the function returns.
 *
 * The function writes `id_count` items to `out_sizes`, one for each of `ids`.
 */
MLN_API mln_status mln_runtime_measure_regions(
  mln_runtime runtime, const int64_t* ids, size_t id_count, uint64_t* out_sizes,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Makes a request of `url`, which the runtime's mln_url_rewriter rewrites, its
 * mln_request_filter allows or not, with the headers of its mln_header_source,
 * and which its mln_request_callback asks about.
 *
 * Returns:
 * - MLN_STATUS_NOT_FOUND when the filter doesn't allow the request.
 *
 * Lifetimes:
 * The library uses `url` only until the function returns.
 */
MLN_API mln_status mln_runtime_request(
  mln_runtime runtime, mln_buffer_view url, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Loads the plugins at `path`, which the registry holds once it's ready.
 *
 * Lifetimes:
 * The library uses `path` only until the function returns.
 *
 * On success, `out_plugins` holds the new handle when the function returns, and
 * the completion runs once the object is ready.
 */
MLN_API mln_status mln_registry_load(
  mln_buffer_view path, mln_registry* out_plugins,
  const mln_completion* completion, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Releases a mln_registry. */
MLN_API void mln_registry_release(mln_registry plugins) MLN_NOEXCEPT;

/**
 * Creates work that no thread has serviced yet, whose count of services starts
 * at `services`.
 */
MLN_API mln_status mln_host_work_new(
  uint32_t services, mln_host_work* out_work, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Ends the work once a service runs what it left. */
MLN_API mln_status mln_host_work_release(
  mln_host_work work, const mln_completion* completion,
  mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Ends the work in the background. */
MLN_API mln_status mln_host_work_dispose(
  mln_host_work work, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * Runs the work that's ready, and finishes a pending release; the result is how
 * many services ran.
 *
 * Lifetimes:
 * `work` belongs to the first thread that calls one of its thread-bound
 * functions, until it's released: a call of this function from another thread
 * returns MLN_STATUS_WRONG_THREAD.
 *
 * It takes `work` while its release is pending, until that release completes.
 */
MLN_API mln_status mln_host_work_service(
  mln_host_work work, uint32_t* out_count, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/**
 * How many services ran.
 *
 * Lifetimes:
 * `work` belongs to the first thread that calls one of its thread-bound
 * functions, until it's released: a call of this function from another thread
 * returns MLN_STATUS_WRONG_THREAD.
 */
MLN_API mln_status mln_host_work_get_service_count(
  mln_host_work work, uint32_t* out_count, mln_diagnostic* out_diagnostic
) MLN_NOEXCEPT;

/** Releases a mln_cache_view. */
MLN_API void mln_runtime_cache_view_end(mln_cache_view view) MLN_NOEXCEPT;

/** Releases a mln_request_question. */
MLN_API void mln_request_question_release(
  mln_request_question question
) MLN_NOEXCEPT;

#ifdef __cplusplus
}
#endif

#endif  // MAPLIBRE_NATIVE_C_RUNTIME_H
