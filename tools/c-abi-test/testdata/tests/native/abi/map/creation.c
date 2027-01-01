// Map creation through the public ABI: the map the call returns at once, what
// it accepts while it is still creating, and its release before it is ready.

#include "support/frames.h"
#include "support/test_support.h"

// Parks the runtime worker inside a completion on a map of its own, so a map
// created next stays in its creating state until the case releases the gate.
static mln_map park_worker(mln_runtime runtime, mln_test_gate* gate) {
  mln_map parking = mln_test_create_map(runtime);
  mln_test_gate_init(gate);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(parking, gate), "the runtime worker never parked"
  );
  return parking;
}

static void a_creating_map_runs_accepted_work_once_it_is_ready(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_gate gate;
  mln_map parking = park_worker(runtime, &gate);

  mln_test_rpc created = mln_test_rpc_open();
  const mln_msg_create_map map_options = mln_test_map_options();
  mln_map map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_rpc_create_map(
    &created.client, runtime, map_options, created.mailbox, 1, &map, NULL
  ));
  TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, map);

  // A snapshot copies state that only creation makes.
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_INVALID_STATE(mln_test_snapshot(map, &snapshot, NULL));

  // Ordered work, and an attach, queue behind creation.
  mln_test_rpc style = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_set_style_json(
    &style.client, map, mln_test_empty_style_json, style.mailbox, 1, NULL
  ));
  mln_render_attach_options options = {
    .size = sizeof(mln_render_attach_options)
  };
  options.frame_wake = mln_test_pulse_wake();
  options.driver_work_wake = mln_test_pulse_wake();
  mln_test_rpc attach = mln_test_rpc_open();
  mln_test_render_fixture fixture = {0};
  MLN_TEST_OK(
    mln_test_render_fixture_start_attach(map, &options, &attach, &fixture)
  );
  MLN_TEST_OK(mln_test_render_fixture_service(&fixture));
  TEST_ASSERT_FALSE(mln_test_rpc_received(&attach));
  TEST_ASSERT_FALSE(mln_test_rpc_received(&created));
  mln_test_gate_release(&gate);
  MLN_TEST_OK(mln_test_rpc_finish(&created));
  mln_test_rpc_wait(&style);
  MLN_TEST_OK(style.reply.status);
  mln_test_rpc_close(&style);
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &attach));
  mln_test_rpc_close(&attach);
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));

  mln_test_render_demand_forced(&fixture, 1);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(&fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_map(parking);
  mln_test_destroy_runtime(runtime);
}

static void a_map_released_while_creating_reports_creation_first(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_gate gate;
  mln_map parking = park_worker(runtime, &gate);

  mln_test_rpc created = mln_test_rpc_open();
  const mln_msg_create_map map_options = mln_test_map_options();
  mln_map map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_rpc_create_map(
    &created.client, runtime, map_options, created.mailbox, 1, &map, NULL
  ));
  mln_test_rpc released;
  MLN_TEST_OK(mln_test_map_start_release(map, &released));
  mln_test_gate_release(&gate);

  MLN_TEST_OK(mln_test_rpc_finish(&released));
  TEST_ASSERT_TRUE(mln_test_rpc_received(&created));
  MLN_TEST_OK(created.reply.status);
  mln_test_rpc_close(&created);

  mln_test_destroy_map(parking);
  mln_test_destroy_runtime(runtime);
}

static void cancelling_readiness_leaves_the_map_with_the_caller(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_gate gate;
  mln_map parking = park_worker(runtime, &gate);
  mln_test_rpc created = mln_test_rpc_open();
  mln_map map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_rpc_create_map(
    &created.client, runtime, mln_test_map_options(), created.mailbox, 1, &map,
    NULL
  ));
  MLN_TEST_OK(mln_rpc_cancel(&created.client, created.mailbox, 1, NULL));
  MLN_TEST_STATUS(MLN_STATUS_CANCELLED, mln_test_rpc_finish(&created));
  mln_test_gate_release(&gate);
  MLN_TEST_OK(mln_test_map_fence(map));
  MLN_TEST_OK(mln_test_map_release(map));
  mln_test_destroy_map(parking);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(cancelling_readiness_leaves_the_map_with_the_caller);
  RUN_TEST(a_creating_map_runs_accepted_work_once_it_is_ready);
  RUN_TEST(a_map_released_while_creating_reports_creation_first);
}
