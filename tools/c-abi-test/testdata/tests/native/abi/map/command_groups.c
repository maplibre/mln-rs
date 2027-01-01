// Render updates per command: each command publishes at most one, and a
// command group holds every update until its outermost end publishes the
// latest one. Without a render session nothing else publishes an update, so
// the snapshot's render-update generation counts exactly what commands
// published.

#include "support/style.h"
#include "support/test_support.h"

static uint64_t render_update_generation(mln_map map) {
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  return snapshot.latest_render_update_generation;
}

static mln_map create_loaded_map(mln_runtime runtime) {
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  return map;
}

static void add_background_layer(mln_map map, const char* layer_json) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){.json = mln_json_cstr(layer_json)},
    rpc.mailbox, 1, NULL
  ));
}

static bool layer_exists(mln_map map, const char* id) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_layer_json(
    &rpc.client, map, mln_buffer_view_from_cstr(id), rpc.mailbox, 1, NULL
  ));
  char json[512];
  bool found = false;
  MLN_TEST_OK(mln_test_rpc_text(&rpc, json, sizeof(json), &found));
  return found;
}

// Moving a layer removes and re-adds it inside MapLibre, which publishes one
// update for each step unless the command holds them.
static void a_style_command_publishes_one_render_update(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_loaded_map(runtime);
  add_background_layer(map, "{\"id\":\"a\",\"type\":\"background\"}");
  add_background_layer(map, "{\"id\":\"b\",\"type\":\"background\"}");
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_test_drain_all(runtime);
  const uint64_t before = render_update_generation(map);

  MLN_TEST_RPC_OK(mln_rpc_move_style_layer(
    &rpc.client, map, (mln_msg_move_layer){.layer_id = MLN_BUFFER_LITERAL("a")},
    rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_EQUAL_UINT64(before + 1, render_update_generation(map));

  MLN_TEST_OK(mln_test_map_fence(map));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_group_publishes_one_render_update_at_its_end(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_loaded_map(runtime);
  const uint64_t before = render_update_generation(map);

  mln_test_begin_group(map);
  add_background_layer(map, "{\"id\":\"a\",\"type\":\"background\"}");
  add_background_layer(map, "{\"id\":\"b\",\"type\":\"background\"}");
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("a"), MLN_BUFFER_LITERAL("background-color"),
      MLN_JSON_LITERAL("\"#ff0000\"")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_move_style_layer(
    &rpc.client, map, (mln_msg_move_layer){.layer_id = MLN_BUFFER_LITERAL("a")},
    rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(layer_exists(map, "a"));
  TEST_ASSERT_EQUAL_UINT64(before, render_update_generation(map));

  TEST_ASSERT_EQUAL_UINT64(before + 1, mln_test_end_group(map));
  TEST_ASSERT_EQUAL_UINT64(before + 1, render_update_generation(map));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void nested_groups_publish_at_the_outermost_end(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_loaded_map(runtime);
  const uint64_t before = render_update_generation(map);

  mln_test_begin_group(map);
  mln_test_begin_group(map);
  add_background_layer(map, "{\"id\":\"a\",\"type\":\"background\"}");
  // The inner end publishes nothing yet, but already names the update that
  // the outer end publishes.
  TEST_ASSERT_EQUAL_UINT64(before + 1, mln_test_end_group(map));
  TEST_ASSERT_EQUAL_UINT64(before, render_update_generation(map));
  add_background_layer(map, "{\"id\":\"b\",\"type\":\"background\"}");
  TEST_ASSERT_EQUAL_UINT64(before + 1, mln_test_end_group(map));
  TEST_ASSERT_EQUAL_UINT64(before + 1, render_update_generation(map));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_failed_command_leaves_the_group_open(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_loaded_map(runtime);
  const uint64_t before = render_update_generation(map);

  mln_test_begin_group(map);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "",
    mln_rpc_remove_style_layer(
      &rpc.client, map, MLN_BUFFER_LITERAL("missing"), rpc.mailbox, 1, NULL
    )
  );
  add_background_layer(map, "{\"id\":\"a\",\"type\":\"background\"}");
  TEST_ASSERT_EQUAL_UINT64(before, render_update_generation(map));

  mln_test_end_group(map);
  TEST_ASSERT_EQUAL_UINT64(before + 1, render_update_generation(map));
  TEST_ASSERT_TRUE(layer_exists(map, "a"));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void an_end_without_an_open_group_fails(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  mln_test_rpc rpc = mln_test_rpc_open();
  for (unsigned i = 0; i < 2; ++i) {
    if (i) {
      mln_test_begin_group(map);
      mln_test_end_group(map);
    }
    MLN_TEST_OK(
      mln_rpc_end_command_group(&rpc.client, map, rpc.mailbox, 1, NULL)
    );
    mln_test_rpc_wait(&rpc);
    MLN_TEST_INVALID_STATE(rpc.reply.status);
    TEST_ASSERT_GREATER_THAN_size_t(0, rpc.reply.diagnostic.size);
    char diagnostic[512];
    TEST_ASSERT_LESS_THAN_size_t(sizeof(diagnostic), rpc.reply.diagnostic.size);
    memcpy(diagnostic, rpc.reply.diagnostic.data, rpc.reply.diagnostic.size);
    diagnostic[rpc.reply.diagnostic.size] = 0;
    TEST_ASSERT_NOT_NULL(strstr(diagnostic, "no open command group"));
  }
  mln_test_rpc_close(&rpc);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A still-image request binds to the update it publishes, which a group would
// hold, so the request fails rather than wait on a stale generation.
static void a_still_image_inside_a_group_fails(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  mln_map map = mln_test_create_map_with_options(runtime, &options);

  mln_test_begin_group(map);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, "",
    mln_rpc_request_still_image(&rpc.client, map, rpc.mailbox, 1, NULL)
  );
  mln_test_end_group(map);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_map_releases_with_an_open_group(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_loaded_map(runtime);

  mln_test_begin_group(map);
  add_background_layer(map, "{\"id\":\"a\",\"type\":\"background\"}");
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void the_mailbox_drains_all_ready_commands_in_order(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_rpc rpc = mln_test_rpc_open();
  const uint64_t first = UINT64_MAX;
  MLN_TEST_INVALID(
    mln_rpc_begin_command_group(&rpc.client, map, rpc.mailbox, 0, NULL)
  );
  MLN_TEST_OK(
    mln_rpc_begin_command_group(&rpc.client, map, rpc.mailbox, first, NULL)
  );
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_ALREADY_EXISTS,
    mln_rpc_begin_command_group(&rpc.client, map, rpc.mailbox, first, NULL)
  );
  MLN_TEST_OK(
    mln_rpc_end_command_group(&rpc.client, map, rpc.mailbox, 2, NULL)
  );
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_reply* batch = &rpc.client.reply;
  MLN_TEST_OK(mln_mailbox_drain(rpc.mailbox, batch, NULL));
  mln_wire_reader reader = {batch->message.data, batch->message.length};
  uint64_t count;
  TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
  TEST_ASSERT_EQUAL_UINT64(2, count);
  mln_msg_envelope reply;
  TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &reply));
  TEST_ASSERT_EQUAL_UINT64(first, reply.correlation);
  MLN_TEST_OK(reply.status);
  TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &reply));
  TEST_ASSERT_EQUAL_UINT64(2, reply.correlation);
  MLN_TEST_OK(reply.status);
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  mln_test_rpc_close(&rpc);
  MLN_TEST_INVALID_STATE(mln_mailbox_drain(rpc.mailbox, batch, NULL));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(the_mailbox_drains_all_ready_commands_in_order);
  RUN_TEST(a_style_command_publishes_one_render_update);
  RUN_TEST(a_group_publishes_one_render_update_at_its_end);
  RUN_TEST(nested_groups_publish_at_the_outermost_end);
  RUN_TEST(a_failed_command_leaves_the_group_open);
  RUN_TEST(an_end_without_an_open_group_fails);
  RUN_TEST(a_still_image_inside_a_group_fails);
  RUN_TEST(a_map_releases_with_an_open_group);
}
