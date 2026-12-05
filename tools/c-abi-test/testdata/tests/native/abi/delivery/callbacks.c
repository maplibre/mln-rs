// Queued callback registrations beyond completions, logs, and providers.

#include "support/delivery.h"
#include "support/style.h"
#include "support/test_support.h"

// The source ID, tile, and request handle of the calls this file's queues
// ran, by call log index.
static char seen_source_ids[mln_test_max_calls][16];
static mln_canonical_tile_id seen_tiles[mln_test_max_calls];
static mln_tile_request held_tile_requests[mln_test_max_calls];
static size_t held_tile_request_count;
static mln_resource_request seen_requests[mln_test_max_calls];

static void record_tile_call(
  char kind, void* user_data, mln_buffer_view source_id,
  mln_canonical_tile_id tile_id
) {
  if (mln_test_calls.count < mln_test_max_calls) {
    snprintf(
      seen_source_ids[mln_test_calls.count], sizeof(seen_source_ids[0]), "%.*s",
      (int)source_id.size, (const char*)source_id.data
    );
    seen_tiles[mln_test_calls.count] = tile_id;
  }
  mln_test_record_call(kind, user_data, MLN_STATUS_OK, 0);
}

// The queue that a held request's cancellation runs on, and the call log
// index of each held request's fetch.
static mln_delivery_queue cancellation_queue;
static size_t held_fetch_calls[mln_test_max_calls];

// Records a held request's cancellation as a call that names its fetch's
// source and tile; an answer or a release resolves it without a call.
static void record_cancel_tile(
  void* user_data, const mln_completion_result* result
) {
  if (result->status != MLN_STATUS_OK || !*(const bool*)result->value) return;
  const size_t fetch = *(const size_t*)user_data;
  if (mln_test_calls.count < mln_test_max_calls) {
    memcpy(
      seen_source_ids[mln_test_calls.count], seen_source_ids[fetch],
      sizeof(seen_source_ids[0])
    );
    seen_tiles[mln_test_calls.count] = seen_tiles[fetch];
  }
  mln_test_record_call('x', NULL, MLN_STATUS_OK, 0);
}

static void record_fetch(
  void* user_data, const mln_plugin_tile_fetch_info* info,
  mln_tile_request request
) {
  const size_t fetch = mln_test_calls.count;
  record_tile_call('f', user_data, info->source_id, info->tile_id);
  if (held_tile_request_count >= mln_test_max_calls ||
      fetch >= mln_test_max_calls) {
    mln_tile_request_release(request);
    return;
  }
  held_fetch_calls[held_tile_request_count] = fetch;
  const mln_completion cancellation = {
    .size = sizeof(mln_completion),
    .callback = record_cancel_tile,
    .user_data = &held_fetch_calls[held_tile_request_count],
    .queue = cancellation_queue,
  };
  MLN_TEST_OK(mln_tile_request_wait_for_cancellation(request, &cancellation, NULL));
  held_tile_requests[held_tile_request_count++] = request;
}

static size_t count_kind(char kind) {
  size_t total = 0;
  for (size_t index = 0;
       index < mln_test_calls.count && index < mln_test_max_calls; ++index) {
    total += mln_test_calls.calls[index].kind == kind;
  }
  return total;
}

typedef struct queued_source {
  mln_delivery_queue queue;
  size_t fetches;
  size_t cancels;
} queued_source;

static bool source_reached(void* context) {
  queued_source* source = context;
  (void)mln_delivery_queue_dispatch(source->queue, NULL);
  return count_kind('f') >= source->fetches &&
         count_kind('x') >= source->cancels;
}

static const mln_canonical_tile_id root_tile = {.z = 0, .x = 0, .y = 0};

static void a_plugin_source_runs_its_fetches_and_cancels_then_its_release(
  void
) {
  mln_test_calls_reset();
  held_tile_request_count = 0;
  mln_test_delivery_queue queue;
  mln_test_delivery_queue_create(&queue);
  cancellation_queue = queue.handle;
  int token = 0;

  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_registry_builder_create(&builder, NULL));
  MLN_TEST_OK(mln_registry_builder_register_builtins(builder, NULL));

  // A queue does not stand in for the fetch callback.
  const mln_plugin_source_type_options refused_options = {
    .size = sizeof(mln_plugin_source_type_options),
    .name = MLN_BUFFER_LITERAL("test.refused-queued"),
    .kind = {.kind = MLN_PLUGIN_SOURCE_KIND_GEOMETRY},
  };
  const mln_plugin_source_handler refused_handler = {
    .size = sizeof(mln_plugin_source_handler),
    .queue = queue.handle,
  };
  MLN_TEST_INVALID(mln_registry_builder_register_source_type(
    builder, &refused_options, &refused_handler, NULL
  ));

  const mln_plugin_source_type_options source_options = {
    .size = sizeof(mln_plugin_source_type_options),
    .name = MLN_BUFFER_LITERAL("test.queued-source"),
    .kind = {.kind = MLN_PLUGIN_SOURCE_KIND_GEOMETRY},
  };
  const mln_plugin_source_handler handler = {
    .size = sizeof(mln_plugin_source_handler),
    .callback = record_fetch,
    .user_data = &token,
    .release_user_data = mln_test_record_release,
    .queue = queue.handle,
  };
  MLN_TEST_OK(mln_registry_builder_register_source_type(
    builder, &source_options, &handler, NULL
  ));
  MLN_TEST_OK(mln_registry_builder_build(builder, &registry, NULL));
  mln_registry_builder_release(builder);

  mln_runtime runtime = mln_test_create_runtime_with_options((mln_runtime_options){
    .size = sizeof(mln_runtime_options),
    .registry = registry,
  });
  mln_registry_release(registry);
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);

  MLN_TEST_AWAIT_OK(mln_map_add_style_source_json(
    map, MLN_BUFFER_LITERAL("queued"),
    MLN_BUFFER_LITERAL("{\"type\":\"test.queued-source\"}"),
    &completion.descriptor, NULL
  ));
  MLN_TEST_AWAIT_OK(mln_map_add_style_layer_json(
    map,
    MLN_BUFFER_LITERAL(
      "{\"id\":\"queued-dots\",\"type\":\"circle\",\"source\":\"queued\"}"
    ),
    MLN_BUFFER_LITERAL(""), &completion.descriptor, NULL
  ));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  queued_source fetched = {.queue = queue.handle, .fetches = 1};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, source_reached, &fetched, "the queued fetch"
  ));
  TEST_ASSERT_EQUAL_CHAR('f', mln_test_call_at(0)->kind);
  TEST_ASSERT_EQUAL_PTR(&token, mln_test_call_at(0)->user_data);
  TEST_ASSERT_EQUAL_UINT32(root_tile.z, seen_tiles[0].z);

  MLN_TEST_AWAIT_OK(mln_map_invalidate_source_tile(
    map, MLN_BUFFER_LITERAL("queued"), root_tile, &completion.descriptor, NULL
  ));
  queued_source refetched = {.queue = queue.handle, .fetches = 2, .cancels = 1};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, source_reached, &refetched, "the queued cancel and refetch"
  ));

  // The cancel that this invalidation queues runs before the final release.
  MLN_TEST_OK(mln_delivery_queue_dispatch(queue.handle, NULL));
  const int wakes = atomic_load(&queue.wakes);
  MLN_TEST_AWAIT_OK(mln_map_invalidate_source_tile(
    map, MLN_BUFFER_LITERAL("queued"), root_tile, &completion.descriptor, NULL
  ));
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&queue.wakes, wakes + 1));
  mln_test_render_fixture_destroy(&fixture);
  MLN_TEST_AWAIT_OK(mln_map_remove_style_layer(
    map, MLN_BUFFER_LITERAL("queued-dots"), &completion.descriptor, NULL
  ));
  MLN_TEST_AWAIT_OK(mln_map_remove_style_source(
    map, MLN_BUFFER_LITERAL("queued"), &completion.descriptor, NULL
  ));
  for (size_t index = 0; index < held_tile_request_count; index += 1) {
    mln_tile_request_release(held_tile_requests[index]);
  }
  held_tile_request_count = 0;
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  const size_t before_release = mln_test_calls.count;
  mln_test_dispatch_until_calls(queue.handle, before_release + 2);
  TEST_ASSERT_EQUAL_CHAR('x', mln_test_call_at(before_release)->kind);
  TEST_ASSERT_EQUAL_CHAR('r', mln_test_call_at(mln_test_calls.count - 1)->kind);
  TEST_ASSERT_EQUAL_size_t(1, mln_test_count_calls('r', &token));
  // Every queued call named the source's ID.
  for (size_t index = 0; index < mln_test_calls.count; index += 1) {
    if (mln_test_call_at(index)->kind == 'r') continue;
    TEST_ASSERT_EQUAL_STRING("queued", seen_source_ids[index]);
  }

  mln_test_delivery_queue_release(&queue);
}

static void keep_request(
  void* user_data, const mln_resource_request_info* info,
  mln_resource_request handle
) {
  (void)info;
  if (mln_test_calls.count < mln_test_max_calls) {
    seen_requests[mln_test_calls.count] = handle;
  }
  mln_test_record_call('p', user_data, MLN_STATUS_OK, 0);
}

// Records a request's cancellation, with whether the library cancelled it.
static void record_cancellation(
  void* user_data, const mln_completion_result* result
) {
  const bool cancelled =
    result->status == MLN_STATUS_OK && *(const bool*)result->value;
  mln_test_record_call('k', user_data, result->status, cancelled ? 1 : 0);
}

static void a_request_cancellation_runs_its_completion_then_its_release(void) {
  mln_test_calls_reset();
  mln_test_delivery_queue queue;
  mln_test_delivery_queue_create(&queue);
  const mln_resource_provider provider = {
    .size = sizeof(mln_resource_provider),
    .callback = keep_request,
    .queue = queue.handle,
  };
  mln_runtime runtime = mln_test_create_runtime();
  MLN_TEST_OK(mln_test_set_resource_provider(runtime, &provider));
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_url(map, "custom://cancel-queued.json"));

  mln_test_dispatch_until_calls(queue.handle, 1);
  TEST_ASSERT_EQUAL_CHAR('p', mln_test_call_at(0)->kind);
  const mln_resource_request handle = seen_requests[0];

  int token = 0;
  mln_completion completion = {
    .size = sizeof(mln_completion),
    .user_data = &token,
    .release_user_data = mln_test_record_release,
    .queue = queue.handle,
  };
  MLN_TEST_INVALID(
    mln_resource_request_wait_for_cancellation(handle, &completion, NULL)
  );
  completion.callback = record_cancellation;
  MLN_TEST_OK(mln_resource_request_wait_for_cancellation(handle, &completion, NULL));

  // A new style discards the pending style request.
  MLN_TEST_OK(mln_test_map_set_style_json(map, mln_test_empty_style_json));
  mln_test_dispatch_until_calls(queue.handle, 3);
  TEST_ASSERT_EQUAL_CHAR('k', mln_test_call_at(1)->kind);
  TEST_ASSERT_EQUAL_PTR(&token, mln_test_call_at(1)->user_data);
  MLN_TEST_OK(mln_test_call_at(1)->status);
  TEST_ASSERT_EQUAL_UINT64(1, mln_test_call_at(1)->generation);
  TEST_ASSERT_EQUAL_CHAR('r', mln_test_call_at(2)->kind);
  TEST_ASSERT_EQUAL_PTR(&token, mln_test_call_at(2)->user_data);
  mln_resource_request_release(handle);

  MLN_TEST_OK(mln_test_clear_resource_provider(runtime));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_delivery_queue_release(&queue);
}

MLN_TEST_GROUP {
  RUN_TEST(a_plugin_source_runs_its_fetches_and_cancels_then_its_release);
  RUN_TEST(a_request_cancellation_runs_its_completion_then_its_release);
}
