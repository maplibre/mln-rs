// One-shot completions: when they run and release, and how discarded commands
// are fenced by a later completion.

#include "support/frames.h"
#include "support/test_support.h"

static void discarded_commands_publish_state_and_events_before_a_later_query(
  void
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_test_drain_all(runtime);

  mln_view_map_snapshot before = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &before, NULL));
  const mln_msg_logical_extent extent = {
    .width = 96, .height = 80, .scale_factor = 1.0
  };
  const mln_msg_camera_update camera = {.camera.zoom = {true, 4}};
  const mln_msg_map_settings tile = {.prefetch_zoom_delta = {true, 2}};
  MLN_TEST_OK(mln_test_resize(map, extent, NULL));
  MLN_TEST_OK(mln_test_submit_settings(map, tile, NULL));
  MLN_TEST_RPC_DISCARD(mln_rpc_update_camera(&client, map, camera, 0, 0, NULL));
  MLN_TEST_OK(mln_test_map_request_repaint(map));
  MLN_TEST_OK(mln_test_map_fence(map));

  mln_view_map_snapshot after = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &after, NULL));
  TEST_ASSERT_GREATER_THAN_UINT64(before.generation, after.generation);
  TEST_ASSERT_EQUAL_UINT32(96, after.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(80, after.view.extent.height);
  TEST_ASSERT_EQUAL_UINT32(2, after.tile.prefetch_zoom_delta);
  TEST_ASSERT_EQUAL_DOUBLE(4, after.view.camera.zoom);
  TEST_ASSERT_GREATER_THAN_size_t(
    0, mln_test_drain_counting(runtime, MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE)
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_later_command_completion_fences_discarded_commands(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const mln_msg_map_settings tile = {.prefetch_zoom_delta = {true, 2}};
  MLN_TEST_OK(mln_test_submit_settings(
    map, (mln_msg_map_settings){.event_mask = {true, 0}}, NULL
  ));
  MLN_TEST_OK(mln_test_submit_settings(map, tile, NULL));
  MLN_TEST_RPC_OK(
    mln_rpc_request_repaint(&rpc.client, map, rpc.mailbox, 1, NULL)
  );
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT64(0, snapshot.event_mask);
  TEST_ASSERT_EQUAL_UINT32(2, snapshot.tile.prefetch_zoom_delta);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void discarded_commands_keep_synchronous_validation(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_diagnostic diagnostic = {.size = sizeof(diagnostic)};
  MLN_TEST_INVALID(mln_test_submit_settings(
    map, (mln_msg_map_settings){.event_mask = {true, UINT64_MAX}}, &diagnostic
  ));
  TEST_ASSERT_NOT_NULL(strstr(diagnostic.message, "mask"));
  MLN_TEST_INVALID(mln_test_resize(map, (mln_msg_logical_extent){0}, NULL));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void queries_operations_and_lifecycle_require_a_completion(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_map created = MLN_HANDLE_NULL;
  mln_rpc_client client = {0};
  MLN_TEST_INVALID(mln_rpc_camera(&client, map, 0, 0, NULL));
  MLN_TEST_INVALID(mln_rpc_request_still_image(&client, map, 0, 0, NULL));
  MLN_TEST_INVALID(mln_rpc_create_map(
    &client, runtime, mln_test_map_options(), 0, 0, &created, NULL
  ));
  MLN_TEST_INVALID(mln_rpc_release_map(&client, map, 0, 0, NULL));
  MLN_TEST_INVALID(mln_rpc_release_runtime(&client, runtime, 0, 0, NULL));
  mln_rpc_close(&client);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_session_barrier_fences_a_discarded_resize(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_msg_render_snapshot before = {0};
  MLN_TEST_OK(mln_test_render_snapshot(fixture.map, &before, NULL));
  const mln_logical_size extent = {.width = 96, .height = 80};
  MLN_TEST_OK(mln_test_resize(
    fixture.map, mln_test_render_extent(fixture.map, extent), NULL
  ));
  MLN_TEST_OK(mln_test_render_run(&fixture, mln_rpc_render_barrier));
  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_render_snapshot(fixture.map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(96, snapshot.extent.width);
  TEST_ASSERT_EQUAL_UINT32(80, snapshot.extent.height);
  TEST_ASSERT_EQUAL_UINT64(before.generation + 1, snapshot.generation);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(discarded_commands_publish_state_and_events_before_a_later_query);
  RUN_TEST(a_later_command_completion_fences_discarded_commands);
  RUN_TEST(discarded_commands_keep_synchronous_validation);
  RUN_TEST(queries_operations_and_lifecycle_require_a_completion);
  RUN_TEST(a_session_barrier_fences_a_discarded_resize);
}
