// Frame demands and the results they produce.

#include "support/frames.h"
#include "support/test_support.h"

static mln_msg_render_snapshot read_snapshot(mln_map map) {
  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_render_snapshot(map, &snapshot, NULL));
  return snapshot;
}

static void attach(
  mln_runtime* runtime, mln_map* map, mln_test_render_fixture* fixture
) {
  *runtime = mln_test_create_runtime();
  *map = mln_test_create_map(*runtime);
  mln_test_render_prepare_map(*map);
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_borrowed(*map, fixture));
}

// attach() for a case that resizes the session, which only a session that
// owns its texture does.
static void attach_offscreen(
  mln_runtime* runtime, mln_map* map, mln_test_render_fixture* fixture
) {
  *runtime = mln_test_create_runtime();
  *map = mln_test_create_map(*runtime);
  mln_test_render_prepare_map(*map);
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(*map, fixture));
}

static void detach(
  mln_runtime runtime, mln_map map, mln_test_render_fixture* fixture
) {
  mln_test_render_fixture_destroy(fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Runs a driver command to completion, so everything the driver was given
// before it has run.
static void fence_driver(const mln_test_render_fixture* fixture) {
  MLN_TEST_OK(mln_test_render_run(fixture, mln_rpc_reduce_memory_use));
}

// The result of the one demand a batch holds, which this releases.
static mln_msg_frame_result take_one_result(
  const mln_test_render_fixture* fixture
) {
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  return result;
}

typedef struct frame_wake_wait {
  const mln_test_render_fixture* fixture;
  unsigned int before;
} frame_wake_wait;

static bool frame_woke(void* context) {
  const frame_wake_wait* wait = context;
  return atomic_load(&wait->fixture->frame_wakes) != wait->before;
}

static void frame_results_wake_the_host_and_drain_into_a_sequence(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  mln_rpc_client client = {0};
  mln_wire_sequence empty = {.count = 1};
  MLN_TEST_OK(mln_rpc_drain_frame_results(&client, fixture.map, &empty, NULL));
  TEST_ASSERT_EQUAL_size_t(0, empty.count);
  mln_msg_frame_demand demand = {0};
  demand.mode = 1U << 8U;
  demand.token = 200;
  MLN_TEST_INVALID(mln_test_demand_frame(fixture.map, demand, NULL));
  frame_wake_wait wake = {
    .fixture = &fixture, .before = atomic_load(&fixture.frame_wakes)
  };
  demand = (mln_msg_frame_demand){0};
  demand.token = 201;
  MLN_TEST_OK(mln_test_demand_frame(fixture.map, demand, NULL));
  MLN_TEST_OK(mln_test_render_step_until(
    &fixture, frame_woke, &wake, mln_test_deadline_default(), "a frame wake"
  ));
  const unsigned int woke = atomic_load(&fixture.frame_wakes);
  MLN_TEST_INVALID(
    mln_rpc_drain_frame_results(&client, fixture.map, NULL, NULL)
  );
  mln_wire_sequence batch;
  MLN_TEST_OK(mln_rpc_drain_frame_results(&client, fixture.map, &batch, NULL));
  TEST_ASSERT_EQUAL_UINT32(woke, atomic_load(&fixture.frame_wakes));
  TEST_ASSERT_EQUAL_size_t(1, batch.count);
  mln_msg_frame_result result;
  TEST_ASSERT_TRUE(mln_wire_read_frame_result(&batch.items, &result));
  TEST_ASSERT_EQUAL_UINT64(201, result.token);
  TEST_ASSERT_EQUAL_size_t(0, batch.items.length);
  mln_rpc_close(&client);
  detach(runtime, map, &fixture);
}

static void a_barrier_ends_a_demand_while_the_ring_stays_acquired(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  mln_acquired_frame first = mln_test_render_and_acquire(&fixture, 201);
  mln_acquired_frame second = mln_test_render_and_acquire(&fixture, 202);
  mln_gpu_sync producer = {.size = sizeof(mln_gpu_sync)};
  MLN_TEST_OK(mln_test_producer_sync(first, &producer, NULL));
  mln_msg_render_capabilities capabilities = {0};
  MLN_TEST_OK(mln_test_render_capabilities(fixture.map, &capabilities, NULL));
  TEST_ASSERT_EQUAL_UINT32(capabilities.producer_sync_kind, producer.kind);

  mln_test_render_demand_forced(&fixture, 203);
  MLN_TEST_OK(mln_test_render_run(&fixture, mln_rpc_render_barrier));
  const mln_msg_frame_result cancelled = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(203, cancelled.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_NO_UPDATE, cancelled.disposition
  );
  mln_msg_render_snapshot snapshot = read_snapshot(fixture.map);
  TEST_ASSERT_EQUAL_UINT32(2, snapshot.acquired_frame_count);
  MLN_TEST_INVALID_STATE(mln_test_map_detach_target(fixture.map));

  mln_test_render_release_frame(&first);
  first = mln_test_render_and_acquire(&fixture, 204);

  // The parked demand gets a result whichever of the release and the detach
  // reaches it first.
  mln_test_render_demand_forced(&fixture, 503);
  fence_driver(&fixture);
  mln_test_render_release_frame(&first);
  mln_test_render_release_frame(&second);
  MLN_TEST_OK(mln_test_map_detach_target(fixture.map));
  mln_test_frame_batch* batch = NULL;
  MLN_TEST_OK(mln_test_drain_frame_results(fixture.map, &batch, NULL));
  bool reported = false;
  for (size_t index = 0; index < batch->count; index += 1) {
    reported |= batch->results[index].token == 503;
  }
  mln_test_free_frames(batch);
  TEST_ASSERT_TRUE(reported);
  snapshot = read_snapshot(fixture.map);
  TEST_ASSERT_EQUAL_UINT32(MLN_RENDER_STATE_DETACHED, snapshot.state);
  detach(runtime, map, &fixture);
}

static void sustained_demands_past_the_ring_depth_keep_the_newest_frames(void) {
  enum { demand_count = 5 };
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  for (uint64_t token = 1; token <= demand_count; token += 1) {
    mln_test_render_demand_forced(&fixture, token);
  }
  mln_msg_frame_result results[demand_count];
  mln_test_render_wait_for_result_list(&fixture, demand_count, results);
  uint64_t previous_generation = 0;
  for (size_t index = 0; index < demand_count; index += 1) {
    TEST_ASSERT_EQUAL_UINT64(index + 1, results[index].token);
    TEST_ASSERT_EQUAL_UINT32(
      MLN_FRAME_DISPOSITION_RENDERED, results[index].disposition
    );
    TEST_ASSERT_GREATER_THAN_UINT64(
      previous_generation, results[index].frame_generation
    );
    previous_generation = results[index].frame_generation;
  }

  // The ring holds the last two frames. Acquiring takes the newest and drops
  // the one before it.
  mln_acquired_frame frame = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_acquire_frame(fixture.map, &frame, NULL));
  mln_msg_frame_result result = {0};
  mln_rpc_client result_client = {0};
  MLN_TEST_OK(
    mln_rpc_acquired_frame_result(&result_client, frame, &result, NULL)
  );
  mln_rpc_close(&result_client);
  TEST_ASSERT_EQUAL_UINT64(demand_count, result.token);
  mln_acquired_frame extra = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_acquire_frame(fixture.map, &extra, NULL));
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, extra);
  mln_test_render_release_frame(&frame);
  detach(runtime, map, &fixture);
}

static void resizes_apply_in_order_and_publish_generations(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach_offscreen(&runtime, &map, &fixture);
  mln_test_render_demand_forced(&fixture, 301);
  const mln_msg_frame_result old_frame = take_one_result(&fixture);

  const mln_logical_size extent = {.width = 96, .height = 48};
  MLN_TEST_INVALID(mln_test_resize(
    fixture.map,
    (mln_msg_logical_extent){.width = 0, .height = 48, .scale_factor = 1.0},
    NULL
  ));
  MLN_TEST_INVALID(mln_test_resize(
    fixture.map,
    (mln_msg_logical_extent){.width = 96, .height = 48, .scale_factor = 0.0},
    NULL
  ));
  mln_test_render_demand_forced(&fixture, 302);
  MLN_TEST_OK(mln_test_render_resize(
    &fixture, mln_test_render_extent(fixture.map, extent)
  ));
  TEST_ASSERT_EQUAL_UINT64(
    old_frame.generation, take_one_result(&fixture).generation
  );
  mln_test_render_demand_forced(&fixture, 303);
  const mln_msg_frame_result new_frame = take_one_result(&fixture);
  TEST_ASSERT_GREATER_THAN_UINT64(old_frame.generation, new_frame.generation);
  TEST_ASSERT_GREATER_THAN_UINT64(
    old_frame.frame_generation, new_frame.frame_generation
  );
  mln_msg_render_snapshot snapshot = read_snapshot(fixture.map);
  TEST_ASSERT_EQUAL_UINT32(96, snapshot.extent.width);
  TEST_ASSERT_EQUAL_UINT32(48, snapshot.extent.height);
  TEST_ASSERT_DOUBLE_WITHIN(0.0, 1.0, snapshot.extent.scale_factor);
  TEST_ASSERT_EQUAL_UINT64(new_frame.generation, snapshot.generation);

  const mln_logical_size second = {.width = 128, .height = 72};
  mln_test_rpc first_resize = mln_test_rpc_open();
  mln_test_rpc second_resize = mln_test_rpc_open();
  MLN_TEST_OK(mln_test_resize(
    fixture.map, mln_test_render_extent(fixture.map, extent), &first_resize
  ));
  MLN_TEST_OK(mln_test_resize(
    fixture.map, mln_test_render_extent(fixture.map, second), &second_resize
  ));
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &first_resize));
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &second_resize));
  mln_test_rpc_close(&first_resize);
  mln_test_rpc_close(&second_resize);
  snapshot = read_snapshot(fixture.map);
  TEST_ASSERT_EQUAL_UINT32(128, snapshot.extent.width);
  TEST_ASSERT_EQUAL_UINT32(72, snapshot.extent.height);
  detach(runtime, map, &fixture);
}

static void a_session_renders_at_its_maps_scale_factor(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.scale_factor = 3.0;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  const uint64_t old_generation = read_snapshot(fixture.map).generation;

  MLN_TEST_OK(mln_test_render_resize(
    &fixture, mln_test_render_extent(
                fixture.map, (mln_logical_size){.width = 96, .height = 48}
              )
  ));
  const mln_msg_render_snapshot snapshot = read_snapshot(fixture.map);
  TEST_ASSERT_EQUAL_UINT32(96, snapshot.extent.width);
  TEST_ASSERT_EQUAL_UINT32(48, snapshot.extent.height);
  TEST_ASSERT_DOUBLE_WITHIN(0.0, 3.0, snapshot.extent.scale_factor);
  TEST_ASSERT_GREATER_THAN_UINT64(old_generation, snapshot.generation);
  mln_view_map_snapshot map_snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &map_snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(96, map_snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(48, map_snapshot.view.extent.height);
  TEST_ASSERT_DOUBLE_WITHIN(0.0, 3.0, map_snapshot.view.extent.scale_factor);
  detach(runtime, map, &fixture);
}

static void expect_map_size(mln_map map, uint32_t width, uint32_t height) {
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(width, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(height, snapshot.view.extent.height);
}

static void attaching_sizes_the_map_to_the_target(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent =
    (mln_msg_logical_extent){.width = 96, .height = 48, .scale_factor = 1.0};
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  // A later query completes after the resize that the attach submitted.
  MLN_TEST_OK(mln_test_map_fence(map));
  expect_map_size(map, 64, 64);

  mln_test_render_demand_forced(&fixture, 701);
  const mln_msg_frame_result result = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  detach(runtime, map, &fixture);
}

static void a_resize_applies_while_a_command_group_holds_the_update(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach_offscreen(&runtime, &map, &fixture);
  mln_test_begin_group(map);
  MLN_TEST_OK(mln_test_render_resize(
    &fixture, mln_test_render_extent(
                fixture.map, (mln_logical_size){.width = 96, .height = 48}
              )
  ));
  expect_map_size(map, 96, 48);
  const mln_msg_render_snapshot snapshot = read_snapshot(fixture.map);
  TEST_ASSERT_EQUAL_UINT32(96, snapshot.extent.width);
  TEST_ASSERT_EQUAL_UINT32(48, snapshot.extent.height);
  MLN_TEST_OK(mln_test_map_detach_target(fixture.map));
  mln_test_end_group(map);
  detach(runtime, map, &fixture);
}

typedef struct keepalive_wait {
  const mln_test_render_fixture* fixture;
  mln_test_rpc* still;
  bool demand_pending;
  bool failed;
} keepalive_wait;

// Keeps one render-if-needed demand in flight until the still image
// completes, releasing any frame a demand rendered.
static bool still_completed_under_keepalive(void* context) {
  keepalive_wait* wait = context;
  if (wait->demand_pending) {
    mln_test_frame_batch* batch = NULL;
    const mln_status drained =
      mln_test_drain_frame_results(wait->fixture->map, &batch, NULL);
    if (drained == MLN_STATUS_OK && batch == NULL) {
      return false;
    }
    mln_test_free_frames(batch);
    wait->failed = drained != MLN_STATUS_OK;
    wait->demand_pending = false;
    const mln_gpu_sync done = {
      .size = sizeof(mln_gpu_sync), .kind = MLN_GPU_SYNC_CPU_COMPLETE
    };
    mln_acquired_frame frame = MLN_HANDLE_NULL;
    while (mln_test_acquire_frame(wait->fixture->map, &frame, NULL) ==
             MLN_STATUS_OK &&
           frame != MLN_HANDLE_NULL) {
      wait->failed |=
        mln_acquired_frame_release(frame, &done, NULL) != MLN_STATUS_OK;
      frame = MLN_HANDLE_NULL;
    }
  }
  if (wait->failed || mln_test_rpc_received(wait->still)) {
    return true;
  }
  const mln_msg_frame_demand demand = {0};
  wait->failed =
    mln_test_demand_frame(wait->fixture->map, demand, NULL) != MLN_STATUS_OK;
  wait->demand_pending = !wait->failed;
  return wait->failed;
}

// The host's render-if-needed demands mostly resolve on the fast path. Worker
// results and the observer delivery that completes the still run on the
// session scheduler, so a demand that resolves without rendering still drains
// that scheduler rather than strand them.
static void still_image_completes_under_if_needed_keepalive_demands(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  options.initial_extent.width = 64;
  options.initial_extent.height = 64;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  mln_test_rpc still = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_request_still_image(&still.client, map, still.mailbox, 1, NULL)
  );
  keepalive_wait wait = {.fixture = &fixture, .still = &still};
  MLN_TEST_OK(mln_test_render_step_until(
    &fixture, still_completed_under_keepalive, &wait,
    mln_test_deadline_default(), "a still image"
  ));
  TEST_ASSERT_FALSE(wait.failed);
  MLN_TEST_OK(still.reply.status);
  mln_test_rpc_close(&still);
  detach(runtime, map, &fixture);
}

// Demands a frame that renders only if needed and waits for a map update.
static void demand_waiting(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
  demand.token = token;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
}

// The fence runs after the driver evaluated every earlier demand, so a
// demand that is still pending then waits for a map update. The fence
// publishes no map update, which would end the wait.
static void expect_waiting(const mln_test_render_fixture* fixture) {
  mln_test_render_fence(fixture);
  mln_test_frame_batch* batch = NULL;
  MLN_TEST_OK(mln_test_drain_frame_results(fixture->map, &batch, NULL));
  TEST_ASSERT_NULL(batch);
}

static void move_camera(mln_map map, double zoom) {
  const mln_msg_camera_update change = {.camera.zoom = {true, zoom}};
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, change, rpc.mailbox, 1, NULL)
  );
}

static void a_waiting_demand_renders_the_next_map_update(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  mln_test_render_until_idle(runtime, map, &fixture);
  // The idle session drew the map's newest update.
  mln_view_map_snapshot idle = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &idle, NULL));
  const uint64_t idle_generation = idle.latest_render_update_generation;

  demand_waiting(&fixture, 601);
  expect_waiting(&fixture);
  move_camera(map, 2.0);
  const mln_msg_frame_result result = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(601, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  TEST_ASSERT_GREATER_THAN_UINT64(
    idle_generation, result.map_update_generation
  );
  detach(runtime, map, &fixture);
}

static const char eight_layer_style_json[] =
  "{\"version\":8,\"transition\":{\"duration\":0,\"delay\":0},"
  "\"sources\":{},\"layers\":["
  "{\"id\":\"0\",\"type\":\"background\"},"
  "{\"id\":\"1\",\"type\":\"background\"},"
  "{\"id\":\"2\",\"type\":\"background\"},"
  "{\"id\":\"3\",\"type\":\"background\"},"
  "{\"id\":\"4\",\"type\":\"background\"},"
  "{\"id\":\"5\",\"type\":\"background\"},"
  "{\"id\":\"6\",\"type\":\"background\"},"
  "{\"id\":\"7\",\"type\":\"background\"}]}";

static void a_burst_of_held_commands_renders_in_one_frame(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(
    mln_test_map_set_style_json(map, MLN_BUFFER_LITERAL(eight_layer_style_json))
  );
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_test_render_until_idle(runtime, map, &fixture);
  demand_waiting(&fixture, 621);
  expect_waiting(&fixture);

  // A query publishes no render update, so parking the worker in its
  // completion queues the burst behind it with nothing announced ahead.
  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(map, &gate), "the runtime worker never parked"
  );
  static const char layer_ids[] = "01234567";
  mln_test_rpc commands[sizeof(layer_ids) - 1];
  for (size_t index = 0; index < sizeof(layer_ids) - 1; index += 1) {
    commands[index] = mln_test_rpc_open();
    const mln_msg_set_layer_property input = {
      mln_test_buffer_view(&layer_ids[index], 1),
      MLN_BUFFER_LITERAL("background-color"), MLN_JSON_LITERAL("\"#336699\"")
    };
    MLN_TEST_OK(mln_rpc_set_style_layer_property(
      &commands[index].client, map, input, commands[index].mailbox, 1, NULL
    ));
  }
  mln_test_gate_release(&gate);
  for (size_t index = 0; index < sizeof(layer_ids) - 1; index += 1) {
    mln_test_rpc_wait(&commands[index]);
    MLN_TEST_OK(commands[index].reply.status);
    mln_test_rpc_close(&commands[index]);
  }

  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  const mln_msg_frame_result rendered = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(621, rendered.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, rendered.disposition
  );
  TEST_ASSERT_EQUAL_UINT64(
    snapshot.latest_render_update_generation, rendered.map_update_generation
  );
  demand_waiting(&fixture, 622);
  expect_waiting(&fixture);
  detach(runtime, map, &fixture);
}

static mln_test_rpc update_zoom(mln_map map, double zoom) {
  const mln_msg_camera_update change = {.camera.zoom = {true, zoom}};
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_update_camera(&rpc.client, map, change, rpc.mailbox, 1, NULL)
  );
  return rpc;
}

// Services a caller-driven session once, and checks that the demand waits:
// such a session would otherwise run it during the service.
static void expect_demand_waits(const mln_test_render_fixture* fixture) {
  MLN_TEST_OK(mln_test_render_fixture_service(fixture));
  mln_test_frame_batch* batch = NULL;
  MLN_TEST_OK(mln_test_drain_frame_results(fixture->map, &batch, NULL));
  TEST_ASSERT_NULL(batch);
}

// The worker parks after the first camera update. The driver has that newer
// update to draw while the second command waits behind it, and the frame must
// show the second.
static void a_demand_shows_the_commands_sent_before_it(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  mln_test_render_until_idle(runtime, map, &fixture);

  mln_test_gate gate;
  mln_test_gate_init(&gate);
  move_camera(map, 2.0);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(map, &gate), "the runtime worker never parked"
  );
  mln_test_rpc moved = update_zoom(map, 3.0);
  const mln_msg_frame_demand demand = {.token = 631};
  MLN_TEST_OK(mln_test_demand_frame(fixture.map, demand, NULL));
  expect_demand_waits(&fixture);

  mln_test_gate_release(&gate);
  mln_test_rpc_wait(&moved);
  MLN_TEST_OK(moved.reply.status);
  const mln_msg_frame_result result = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(631, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64(
    moved.reply.render_update_generation, result.map_update_generation
  );
  TEST_ASSERT_EQUAL_DOUBLE(3.0, result.view.value.camera.zoom);
  mln_test_rpc_close(&moved);
  detach(runtime, map, &fixture);
}

// A command that changes nothing publishes no update, and the demand behind it
// still finishes once the map applies it.
static void a_demand_behind_a_command_without_an_update_finishes(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  mln_test_render_until_idle(runtime, map, &fixture);

  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(map, &gate), "the runtime worker never parked"
  );
  // No transition has this ID, so cancelling it publishes no update.
  mln_test_rpc cancelled = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_cancel_camera_transitions(
    &cancelled.client, map, (mln_msg_option_u64){true, 1}, cancelled.mailbox, 1,
    NULL
  ));
  const mln_msg_frame_demand demand = {.token = 641};
  MLN_TEST_OK(mln_test_demand_frame(fixture.map, demand, NULL));
  expect_demand_waits(&fixture);

  mln_test_gate_release(&gate);
  MLN_TEST_OK(mln_test_rpc_finish(&cancelled));
  const mln_msg_frame_result result = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(641, result.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_NO_UPDATE, result.disposition);
  detach(runtime, map, &fixture);
}

// A caller-driven detach ends a demand that still waits for the map's commands
// instead of rendering the map without them, even while the runtime worker is
// busy.
static void a_detach_ends_a_demand_waiting_for_commands(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_borrowed_ring(
    map, &fixture, 2, MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD
  ));
  mln_test_render_until_idle(runtime, map, &fixture);

  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_park_map_worker(map, &gate), "the runtime worker never parked"
  );
  mln_test_rpc moved = update_zoom(map, 3.0);
  mln_test_render_demand_forced(&fixture, 661);
  MLN_TEST_OK(mln_test_map_detach_target(fixture.map));
  const mln_msg_frame_result result = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(661, result.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_TARGET_NOT_READY, result.disposition
  );

  mln_test_gate_release(&gate);
  mln_test_rpc_wait(&moved);
  MLN_TEST_OK(moved.reply.status);
  mln_test_rpc_close(&moved);
  detach(runtime, map, &fixture);
}

static void a_waiting_demand_ends_by_supersession_barrier_or_detach(void) {
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture = {0};
  attach(&runtime, &map, &fixture);
  mln_test_render_until_idle(runtime, map, &fixture);

  demand_waiting(&fixture, 611);
  expect_waiting(&fixture);
  demand_waiting(&fixture, 612);
  MLN_TEST_OK(mln_test_render_run(&fixture, mln_rpc_render_barrier));
  mln_msg_frame_result results[2];
  mln_test_render_wait_for_result_list(&fixture, 2, results);
  const mln_msg_frame_result superseded = results[0];
  const mln_msg_frame_result ended = results[1];
  TEST_ASSERT_EQUAL_UINT64(611, superseded.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_SUPERSEDED, superseded.disposition
  );
  TEST_ASSERT_EQUAL_UINT64(612, ended.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_NO_UPDATE, ended.disposition);

  demand_waiting(&fixture, 613);
  expect_waiting(&fixture);
  MLN_TEST_OK(mln_test_map_detach_target(fixture.map));
  const mln_msg_frame_result stranded = take_one_result(&fixture);
  TEST_ASSERT_EQUAL_UINT64(613, stranded.token);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_TARGET_NOT_READY, stranded.disposition
  );
  detach(runtime, map, &fixture);
}

MLN_TEST_GROUP {
  RUN_TEST(frame_results_wake_the_host_and_drain_into_a_sequence);
  RUN_TEST(a_barrier_ends_a_demand_while_the_ring_stays_acquired);
  RUN_TEST(sustained_demands_past_the_ring_depth_keep_the_newest_frames);
  RUN_TEST(resizes_apply_in_order_and_publish_generations);
  RUN_TEST(a_session_renders_at_its_maps_scale_factor);
  RUN_TEST(attaching_sizes_the_map_to_the_target);
  RUN_TEST(a_resize_applies_while_a_command_group_holds_the_update);
  RUN_TEST(still_image_completes_under_if_needed_keepalive_demands);
  RUN_TEST(a_waiting_demand_renders_the_next_map_update);
  RUN_TEST(a_waiting_demand_ends_by_supersession_barrier_or_detach);
  RUN_TEST(a_burst_of_held_commands_renders_in_one_frame);
  RUN_TEST(a_demand_shows_the_commands_sent_before_it);
  RUN_TEST(a_demand_behind_a_command_without_an_update_finishes);
  RUN_TEST(a_detach_ends_a_demand_waiting_for_commands);
}
