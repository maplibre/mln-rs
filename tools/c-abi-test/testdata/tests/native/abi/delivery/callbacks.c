// A custom tile source served by a caller-driven mailbox.

#include "support/delivery.h"
#include "support/style.h"
#include "support/test_support.h"

// The source ID, tile, and request handle of the calls this file's queues
// ran, by call log index.
static char seen_source_ids[mln_test_max_calls][16];
static mln_msg_wire_canonical_tile_id seen_tiles[mln_test_max_calls];
static uint64_t held_tile_requests[mln_test_max_calls];
static size_t held_tile_request_count;
static size_t released_tile_count;

static void record_tile_call(
  char kind, void* user_data, mln_buffer_view source_id,
  mln_msg_wire_canonical_tile_id tile_id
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

static void record_notice(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  TEST_ASSERT_EQUAL_size_t(0, bulk.size);
  if (notice->kind == MLN_NOTICE_TILE_SOURCE_RELEASED) {
    TEST_ASSERT_EQUAL_UINT64(42, notice->data.tile_source_released_value);
    mln_test_record_release(user_data);
    return;
  }
  if (notice->kind == MLN_NOTICE_TILE_RELEASED) {
    const mln_msg_tile_release release = notice->data.tile_released_value;
    TEST_ASSERT_EQUAL_UINT64(42, release.tile.subscription);
    TEST_ASSERT_TRUE(released_tile_count < held_tile_request_count);
    TEST_ASSERT_EQUAL_UINT64(
      held_tile_requests[released_tile_count], release.request
    );
    released_tile_count++;
    record_tile_call(
      'x', user_data, release.tile.source_id, release.tile.tile_id
    );
    return;
  }
  uint64_t request;
  const mln_msg_tile_fetch* info = mln_test_tile_fetch(notice, &request);
  TEST_ASSERT_NOT_NULL(info);
  TEST_ASSERT_EQUAL_UINT64(42, info->tile.subscription);
  if (held_tile_request_count < mln_test_max_calls)
    held_tile_requests[held_tile_request_count++] = request;
  else
    mln_handle_dispose(request, NULL);
  record_tile_call('f', user_data, info->tile.source_id, info->tile.tile_id);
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
  mln_test_host* host;
  size_t fetches;
  size_t cancels;
} queued_source;

static bool source_reached(void* context) {
  queued_source* source = context;
  mln_test_host_drain(source->host, record_notice, source->host->context);
  return count_kind('f') >= source->fetches &&
         count_kind('x') >= source->cancels;
}

static const mln_msg_wire_canonical_tile_id root_tile = {
  .z = 0, .x = 0, .y = 0
};

static void a_plugin_source_runs_its_fetches_and_cancels_then_its_release(
  void
) {
  mln_test_calls_reset();
  held_tile_request_count = 0;
  released_tile_count = 0;
  mln_test_host queue;
  int token = 0;
  mln_test_host_open(&queue, NULL, &token);
  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  builder = mln_test_create_registry_builder(true);

  const mln_msg_tile_source source_options = {
    .name = MLN_BUFFER_LITERAL("test.queued-source"),
    .kind.kind = MLN_TILE_SOURCE_KIND_GEOMETRY,
    .subscription = 42
  };
  mln_rpc_client client = {0};
  MLN_TEST_INVALID(
    mln_rpc_register_tile_source(&client, builder, source_options, 0, 0, NULL)
  );
  mln_rpc_close(&client);
  MLN_TEST_OK(mln_test_register_tiles(&queue, builder, source_options));
  registry = mln_test_build_registry(builder);
  mln_handle_dispose(builder, NULL);

  mln_runtime runtime =
    mln_test_create_runtime_with_options((mln_msg_create_runtime){
      .registry = {true, registry},
    });
  mln_handle_dispose(registry, NULL);
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);

  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("queued"),
      MLN_JSON_LITERAL("{\"type\":\"test.queued-source\"}")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = MLN_JSON_LITERAL(
        "{\"id\":\"queued-dots\",\"type\":\"circle\",\"source\":\"queued\"}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  queued_source fetched = {.host = &queue, .fetches = 1};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, source_reached, &fetched, "the queued fetch"
  ));
  TEST_ASSERT_EQUAL_CHAR('f', mln_test_call_at(0)->kind);
  TEST_ASSERT_EQUAL_PTR(&token, mln_test_call_at(0)->user_data);
  TEST_ASSERT_EQUAL_UINT32(root_tile.z, seen_tiles[0].z);

  MLN_TEST_RPC_OK(mln_rpc_invalidate_source_tiles(
    &rpc.client, map,
    (mln_msg_invalidate_source_tiles){
      .source_id = MLN_BUFFER_LITERAL("queued"),
      .tiles = {.kind = MLN_TILE_SELECTION_TILE, .data.tile_value = root_tile}
    },
    rpc.mailbox, 1, NULL
  ));
  queued_source refetched = {.host = &queue, .fetches = 2, .cancels = 1};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, source_reached, &refetched, "the queued cancel and refetch"
  ));

  // The cancel that this invalidation queues runs before the final release.
  mln_test_host_drain(&queue, record_notice, &token);
  const int wakes = atomic_load(&queue.wakes);
  MLN_TEST_RPC_OK(mln_rpc_invalidate_source_tiles(
    &rpc.client, map,
    (mln_msg_invalidate_source_tiles){
      .source_id = MLN_BUFFER_LITERAL("queued"),
      .tiles = {.kind = MLN_TILE_SELECTION_TILE, .data.tile_value = root_tile}
    },
    rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&queue.wakes, wakes + 1));
  mln_test_render_fixture_destroy(&fixture);
  MLN_TEST_RPC_OK(mln_rpc_remove_style_layer(
    &rpc.client, map, MLN_BUFFER_LITERAL("queued-dots"), rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
    &rpc.client, map, MLN_BUFFER_LITERAL("queued"), rpc.mailbox, 1, NULL
  ));
  for (size_t index = 0; index < held_tile_request_count; index += 1) {
    mln_handle_dispose(held_tile_requests[index], NULL);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  const size_t before_release = mln_test_calls.count;
  mln_test_host_drain(&queue, record_notice, &token);
  TEST_ASSERT_EQUAL_size_t(before_release + 2, mln_test_calls.count);
  TEST_ASSERT_EQUAL_CHAR('x', mln_test_call_at(before_release)->kind);
  TEST_ASSERT_EQUAL_CHAR('r', mln_test_call_at(mln_test_calls.count - 1)->kind);
  TEST_ASSERT_EQUAL_size_t(1, mln_test_count_calls('r', &token));
  // Every queued call named the source's ID.
  for (size_t index = 0; index < mln_test_calls.count; index += 1) {
    if (mln_test_call_at(index)->kind == 'r') continue;
    TEST_ASSERT_EQUAL_STRING("queued", seen_source_ids[index]);
  }

  mln_test_host_close(&queue);
}

MLN_TEST_GROUP {
  RUN_TEST(a_plugin_source_runs_its_fetches_and_cancels_then_its_release);
}
