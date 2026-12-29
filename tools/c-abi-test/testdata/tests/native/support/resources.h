#ifndef MLN_NATIVE_TESTS_RESOURCES_H
#define MLN_NATIVE_TESTS_RESOURCES_H

// Helpers for the resource suites: settling runtime resource configuration
// commands, and a scripted resource provider that answers from a table and
// records every request it sees.

#include <stdatomic.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "maplibre_native_c.h"
#include "maplibre_rpc.h"

#ifdef __cplusplus
extern "C" {
#endif

// A host can drain from the wake, or wait for a wake and drain on its own
// thread.
typedef void (*mln_test_host_visit)(
  void*, const mln_view_notice*, mln_buffer_view
);
typedef struct mln_test_host {
  uint64_t mailbox;
  atomic_int wakes;
  atomic_bool ready;
  atomic_bool released;
  mln_test_host_visit visit;
  void* context;
} mln_test_host;

void mln_test_host_open(
  mln_test_host* host, mln_test_host_visit visit, void* context
);
void mln_test_host_wait(mln_test_host* host);
void mln_test_host_drain(
  mln_test_host* host, mln_test_host_visit visit, void* context
);
void mln_test_host_close(mln_test_host* host);
mln_status mln_test_register_tiles(
  mln_test_host* host, mln_registry_builder builder, mln_msg_tile_source input
);
const mln_msg_tile_fetch* mln_test_tile_fetch(
  const mln_view_notice* notice, uint64_t* handle
);
mln_status mln_test_answer_tile(
  uint64_t handle, mln_msg_tile_answer answer, mln_buffer_view data
);
mln_status mln_test_tile_data(
  uint64_t handle, uint32_t kind, mln_buffer_view data
);

void mln_test_enable_provider(
  mln_runtime runtime, mln_test_host* host, mln_msg_resource_provider config
);
void mln_test_clear_provider(mln_runtime runtime);
void mln_test_serve(
  mln_runtime runtime, mln_test_host* host, mln_test_host_visit visit,
  void* context
);
const mln_msg_resource_request* mln_test_resource(
  const mln_view_notice* notice, uint64_t* handle
);
void mln_test_enable_transform(mln_runtime runtime, mln_test_host* host);
void mln_test_clear_transform(mln_runtime runtime);
mln_status mln_test_answer_transform(
  uint64_t request, mln_msg_transform_answer answer
);
mln_status mln_test_transform_request_rewrite(
  uint64_t request, const char* url
);

// A runtime whose ambient cache keeps what maps load. A browser runtime without
// a cache file starts with no ambient cache, so this one gives it a budget.
mln_runtime mln_test_create_caching_runtime(void);

// The current time, in milliseconds since the Unix epoch.
int64_t mln_test_now_unix_ms(void);

bool mln_test_await_loading_failure(
  mln_runtime runtime, mln_map map, char* out_message, size_t capacity
);
// Waits for the map's MAP_STYLE_LOADED event. Reports false, with the failure
// message as the case's message, when the map fails to load instead.
bool mln_test_await_style_loaded(mln_runtime runtime, mln_map map);

typedef struct mln_test_response {
  mln_msg_resource_answer metadata;
  mln_buffer_view body;
} mln_test_response;

// One resource the scripted provider answers. A held resource is claimed and
// left unanswered for the case to complete through its recorded handle. A case
// that answers a repeat request differently, such as a revalidation, scripts
// that answer as `later_response` and `later_held`, which apply to every
// request for the URL after the first; the table stays unchanged while the
// provider reads it from file source threads.
typedef struct mln_test_provided_resource {
  const char* url;
  mln_test_response response;
  bool held;
  bool has_later_response;
  mln_test_response later_response;
  bool later_held;
} mln_test_provided_resource;

// What the provider saw of one request, copied out of the callback.
typedef struct mln_test_provider_request {
  atomic_bool recorded;
  char requested_url[256];
  uint32_t kind;
  uint32_t usage;
  mln_msg_option_resource_range range;
  mln_msg_option_i64 prior_modified_unix_ms;
  mln_msg_option_i64 prior_expires_unix_ms;
  bool has_prior_etag;
  char prior_etag[64];
  size_t prior_data_size;
  // Set for a held resource; the case completes and releases it.
  uint64_t handle;
} mln_test_provider_request;

#define MLN_TEST_PROVIDER_REQUEST_CAPACITY 64

// Answers the listed resources and fails every other request as not found, so
// a case never reaches the network. It records each request, pulses, and only
// then answers, so a case that observes the answer also observes the record.
// Heap-allocate it or give it static storage: a failing case leaves its
// runtime for the harness to reclaim, and the provider can run until then.
typedef struct mln_test_provider {
  mln_test_host host;
  const mln_test_provided_resource* resources;
  size_t resource_count;
  // How many requests each listed resource has answered or held.
  atomic_int* matches;
  atomic_int request_count;
  mln_test_provider_request requests[MLN_TEST_PROVIDER_REQUEST_CAPACITY];
} mln_test_provider;

// Allocates a provider for `resources`, which must outlive it. Free it with
// mln_test_provider_destroy() once the runtime that used it is released.
mln_test_provider* mln_test_provider_create(
  const mln_test_provided_resource* resources, size_t resource_count
);
void mln_test_provider_destroy(mln_test_provider* provider);
// Registers the provider on `runtime` and fails the case when it is refused.
void mln_test_provider_install(
  mln_runtime runtime, mln_test_provider* provider
);
int mln_test_provider_requests(mln_test_provider* provider, const char* url);
// Waits within the default deadline for `count` requests for `url`.
bool mln_test_provider_wait_for_requests(
  mln_test_provider* provider, const char* url, int count
);
// The `index`th recorded request for `url`, or null.
const mln_test_provider_request* mln_test_provider_request_at(
  mln_test_provider* provider, const char* url, int index
);

// A response carrying `text` as its bytes, with every other field unset.
mln_test_response mln_test_text_response(const char* text);
mln_test_response mln_test_error_response(uint32_t reason, const char* message);

// A decoded answer always ends the handle, including on cancellation.
mln_status mln_test_request_cancelled(uint64_t handle, bool* cancelled);
mln_status mln_test_request_answer(
  uint64_t handle, const mln_test_response* response
);
mln_status mln_test_request_pass_through(uint64_t handle);

#ifdef __cplusplus
}
#endif

#endif
