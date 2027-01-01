// The redraw wake, which tells the host that a session has something new to
// draw.

#include "support/frames.h"
#include "support/host_graphics.h"
#include "support/test_support.h"

static atomic_int redraws;

static void count_redraw(void* user_data) {
  (void)user_data;
  atomic_fetch_add(&redraws, 1);
  mln_test_pulse();
}

static mln_render_attach_options redraw_options(void) {
  mln_render_attach_options options = {
    .size = sizeof(mln_render_attach_options)
  };
  options.redraw_wake.callback = count_redraw;
  return options;
}

// Runs after every driver item queued before it, and publishes no map update.
// The case has no demands for the barrier to end.
static void fence_driver(const mln_test_render_fixture* fixture) {
  MLN_TEST_OK(mln_test_render_run(fixture, mln_rpc_render_barrier));
}

static void move_camera(mln_map map, double zoom) {
  mln_msg_camera_update update = {0};
  update.camera.zoom.present = true;
  update.camera.zoom.value = zoom;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
}

// Demands a frame without flags, as a host does after a redraw wake, and
// returns its disposition.
static mln_msg_frame_disposition redraw(
  const mln_test_render_fixture* fixture
) {
  const mln_msg_frame_demand demand = {0};
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  return result.disposition;
}

static void a_change_asks_for_one_redraw_until_the_next_demand(void) {
  atomic_store(&redraws, 0);
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_prepare_map(map);
  const mln_render_attach_options options = redraw_options();
  mln_test_rpc attach = mln_test_rpc_open();
  mln_test_render_fixture fixture = {0};
  MLN_TEST_OK(
    mln_test_render_fixture_start_attach(map, &options, &attach, &fixture)
  );
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &attach));
  mln_test_rpc_close(&attach);

  // The new session has the map to draw.
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&redraws, 1));
  // Further changes wait for the host to demand the frame it asked for.
  move_camera(map, 2.0);
  fence_driver(&fixture);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&redraws));
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, redraw(&fixture));

  mln_test_render_until_idle(runtime, map, &fixture);
  const int idle = atomic_load(&redraws);
  move_camera(map, 3.0);
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&redraws, idle + 1));
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, redraw(&fixture));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_session_without_a_target_asks_for_no_redraw(void) {
  atomic_store(&redraws, 0);
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_prepare_map(map);
  const mln_render_attach_options options = redraw_options();
  mln_test_render_fixture fixture = {0};
  mln_test_rpc attach = mln_test_rpc_open();
  MLN_TEST_OK(mln_test_render_fixture_start_surface_attach(
    map, &options, &attach, &fixture
  ));
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &attach));
  mln_test_rpc_close(&attach);
  mln_test_render_until_idle(runtime, map, &fixture);
  // Answers any redraw that the settling map asked for.
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_NO_UPDATE, redraw(&fixture));

  MLN_TEST_OK(mln_test_render_run(&fixture, mln_rpc_release_target));
  const int released = atomic_load(&redraws);
  move_camera(map, 2.0);
  fence_driver(&fixture);
  TEST_ASSERT_EQUAL_INT(released, atomic_load(&redraws));

  // The new target holds no frame, so the session asks to draw one.
  mln_test_render_surface* next = mln_test_render_fixture_new_surface(&fixture);
  TEST_ASSERT_NOT_NULL(next);
  MLN_TEST_RENDER_AWAIT(
    MLN_STATUS_OK, &fixture,
    mln_test_render_fixture_set_surface(&fixture, next, &completion)
  );
  TEST_ASSERT_TRUE(mln_test_wait_for_count(&redraws, released + 1));
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, redraw(&fixture));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(a_change_asks_for_one_redraw_until_the_next_demand);
  RUN_TEST(a_session_without_a_target_asks_for_no_redraw);
}
