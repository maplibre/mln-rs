// The snapshot generation that every map event carries.

#include "support/style.h"
#include "support/test_support.h"

typedef struct recorded_event {
  uint32_t type;
  uint64_t source;
  uint64_t generation;
  // The camera change mode, or zero for an event without one.
  uint32_t camera_mode;
  // The published snapshot read when the event was drained, set only when the
  // recorder reads snapshots.
  bool snapshot_read;
  double zoom;
  bool fully_loaded;
} recorded_event;

// Drains from any thread: the test thread, a completion, or the runtime's
// event wake. A lock serializes recording and reading.
typedef struct event_recorder {
  atomic_flag lock;
  mln_runtime runtime;
  _Atomic uint64_t map;
  bool read_snapshots;
  recorded_event events[2048];
  size_t count;
  bool overflowed;
  bool drain_failed;
} event_recorder;

static event_recorder recorder = {.lock = ATOMIC_FLAG_INIT};

static void recorder_lock(void) {
  while (
    atomic_flag_test_and_set_explicit(&recorder.lock, memory_order_acquire)) {
  }
}

static void recorder_unlock(void) {
  atomic_flag_clear_explicit(&recorder.lock, memory_order_release);
}

static void recorder_reset(mln_runtime runtime, bool read_snapshots) {
  recorder_lock();
  recorder.runtime = runtime;
  atomic_store(&recorder.map, MLN_HANDLE_NULL);
  recorder.read_snapshots = read_snapshots;
  recorder.count = 0;
  recorder.overflowed = false;
  recorder.drain_failed = false;
  recorder_unlock();
}

static void record_event(const mln_view_runtime_event* event) {
  if (recorder.count == sizeof(recorder.events) / sizeof(*recorder.events)) {
    recorder.overflowed = true;
    return;
  }
  recorded_event* record = &recorder.events[recorder.count];
  recorder.count += 1;
  *record = (recorded_event){
    .type = event->payload.kind,
    .source = event->source,
    .generation = event->generation,
    .camera_mode = event->payload.kind == MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE
                     ? event->payload.data.map_camera_will_change_value.mode
                   : event->payload.kind == MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE
                     ? event->payload.data.map_camera_did_change_value.mode
                     : 0,
  };
  const uint64_t map = atomic_load(&recorder.map);
  if (
    !recorder.read_snapshots || map == MLN_HANDLE_NULL || event->source != map
  ) {
    return;
  }
  mln_view_map_snapshot snapshot = {0};
  if (mln_test_snapshot(map, &snapshot, NULL) != MLN_STATUS_OK) {
    recorder.drain_failed = true;
    return;
  }
  record->snapshot_read = true;
  record->zoom = snapshot.view.camera.zoom;
  record->fully_loaded = snapshot.fully_loaded;
}

static void record_visited_event(
  const mln_view_runtime_event* event, void* context
) {
  (void)context;
  record_event(event);
}

// Drains the queue into the recorder without asserting, so a wake or a
// completion may call it; the recorder keeps a failure for the test to report.
static void recorder_drain(void) {
  recorder_lock();
  if (
    mln_test_dispatch_events(recorder.runtime, record_visited_event, NULL) !=
    MLN_STATUS_OK
  ) {
    recorder.drain_failed = true;
  }
  recorder_unlock();
}

static size_t recorder_count(void) {
  recorder_lock();
  const size_t count = recorder.count;
  recorder_unlock();
  return count;
}

static void assert_recorder_complete(void) {
  recorder_lock();
  const bool failed = recorder.drain_failed;
  const bool overflowed = recorder.overflowed;
  recorder_unlock();
  TEST_ASSERT_FALSE_MESSAGE(failed, "a drain or snapshot read failed");
  TEST_ASSERT_FALSE_MESSAGE(overflowed, "the recorder overflowed");
}

static void assert_map_generations_never_decrease(mln_map map) {
  uint64_t previous = 0;
  size_t seen = 0;
  for (size_t index = 0; index < recorder.count; index += 1) {
    const recorded_event* event = &recorder.events[index];
    if (event->source != map) continue;
    TEST_ASSERT_GREATER_OR_EQUAL_UINT64(previous, event->generation);
    previous = event->generation;
    seen += 1;
  }
  TEST_ASSERT_GREATER_THAN_size_t(0, seen);
}

typedef struct probed_result {
  mln_status status;
  uint64_t generation;
  // Recorder entries [start, end) are the events that reached the handler
  // before the completion.
  size_t start;
  size_t end;
} probed_result;

static probed_result probe_style(mln_map map, mln_buffer_view json) {
  mln_test_rpc rpc = mln_test_rpc_open();
  size_t start = recorder_count();
  MLN_TEST_OK(
    mln_rpc_set_style_json(&rpc.client, map, json, rpc.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&rpc);
  recorder_drain();
  probed_result result = {
    rpc.reply.status, rpc.reply.generation, start, recorder_count()
  };
  mln_test_rpc_close(&rpc);
  return result;
}

static probed_result jump_to_zoom_three(mln_map map) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const size_t start = recorder_count();
  const mln_msg_camera_update jump = {.camera.zoom = {true, 3.0}};
  MLN_TEST_OK(
    mln_rpc_update_camera(&rpc.client, map, jump, rpc.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&rpc);
  recorder_drain();
  probed_result result = {
    rpc.reply.status, rpc.reply.generation, start, recorder_count()
  };
  mln_test_rpc_close(&rpc);
  return result;
}

static size_t count_in_range(
  const probed_result* result, mln_map map, uint32_t type
) {
  size_t found = 0;
  for (size_t index = result->start; index < result->end; index += 1) {
    const recorded_event* event = &recorder.events[index];
    if (event->source == map && event->type == type) found += 1;
  }
  return found;
}

static void assert_range_carries_generation(
  const probed_result* result, mln_map map
) {
  for (size_t index = result->start; index < result->end; index += 1) {
    const recorded_event* event = &recorder.events[index];
    if (event->source != map) continue;
    TEST_ASSERT_EQUAL_UINT64(result->generation, event->generation);
  }
}

static void a_command_queues_its_events_before_it_completes(void) {
  mln_runtime runtime = mln_test_create_runtime();
  recorder_reset(runtime, false);
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_fence(map));
  recorder_drain();
  const size_t creation_end = recorder_count();

  const probed_result style = probe_style(map, mln_test_background_style_json);
  MLN_TEST_OK(style.status);
  TEST_ASSERT_GREATER_THAN_UINT64(0, style.generation);
  TEST_ASSERT_EQUAL_size_t(
    1, count_in_range(&style, map, MLN_EVENT_KIND_MAP_STYLE_LOADED)
  );
  assert_range_carries_generation(&style, map);
  for (size_t index = 0; index < creation_end; index += 1) {
    TEST_ASSERT_LESS_THAN_UINT64(
      style.generation, recorder.events[index].generation
    );
  }

  const probed_result jump = jump_to_zoom_three(map);
  MLN_TEST_OK(jump.status);
  TEST_ASSERT_GREATER_THAN_UINT64(style.generation, jump.generation);
  TEST_ASSERT_EQUAL_size_t(
    1, count_in_range(&jump, map, MLN_EVENT_KIND_MAP_CAMERA_WILL_CHANGE)
  );
  TEST_ASSERT_EQUAL_size_t(
    1, count_in_range(&jump, map, MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE)
  );
  assert_range_carries_generation(&jump, map);

  MLN_TEST_OK(mln_test_map_fence(map));
  recorder_drain();
  assert_recorder_complete();
  assert_map_generations_never_decrease(map);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_failed_command_reports_the_generation_of_its_events(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_fence(map));
  recorder_reset(runtime, false);
  recorder_drain();

  const probed_result failed = probe_style(map, MLN_BUFFER_LITERAL("{"));
  MLN_TEST_STATUS(MLN_STATUS_INVALID_ARGUMENT, failed.status);
  TEST_ASSERT_GREATER_THAN_UINT64(0, failed.generation);
  TEST_ASSERT_EQUAL_size_t(
    1, count_in_range(&failed, map, MLN_EVENT_KIND_MAP_LOADING_FAILED)
  );
  assert_range_carries_generation(&failed, map);
  assert_recorder_complete();

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Drains on every wake, so each event is recorded with the snapshot published
// when the map queued it.
static void drain_on_wake(void* user_data) {
  (void)user_data;
  recorder_drain();
}

static bool recorded(uint32_t type, uint32_t camera_mode) {
  const uint64_t map = atomic_load(&recorder.map);
  recorder_lock();
  bool found = false;
  for (size_t index = 0; index < recorder.count && !found; index += 1) {
    const recorded_event* event = &recorder.events[index];
    found = event->source == map && event->type == type &&
            event->camera_mode == camera_mode;
  }
  recorder_unlock();
  return found;
}

static bool idle_recorded(void* context) {
  (void)context;
  return recorded(MLN_EVENT_KIND_MAP_IDLE, 0);
}

static bool animated_change_recorded(void* context) {
  (void)context;
  return recorded(
    MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE, MLN_CAMERA_CHANGE_MODE_ANIMATED
  );
}

static void state_events_follow_a_snapshot_that_includes_them(void) {
  static const double target_zoom = 5.0;
  mln_msg_create_runtime runtime_options = {0};
  // The fixture's runtime helper installs its own wake, so this creates the
  // runtime directly.
  mln_runtime runtime = MLN_HANDLE_NULL;
  MLN_TEST_OK(
    mln_test_open_runtime(runtime_options, &runtime, MLN_TEST_DIAGNOSTIC)
  );
  recorder_reset(runtime, true);
  mln_test_configure_events(runtime, (mln_wake){.callback = drain_on_wake});
  // The extent the render fixture attaches with, so the first frame renders.
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.width = 64;
  options.initial_extent.height = 64;
  options.event_mask.present = true;
  options.event_mask.value = MLN_EVENT_MASK_MAP_CAMERA_DID_CHANGE |
                             MLN_EVENT_MASK_MAP_LOADING_FINISHED |
                             MLN_EVENT_MASK_MAP_IDLE;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  atomic_store(&recorder.map, map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  MLN_TEST_RPC_OK(mln_rpc_set_style_json(
    &rpc.client, map, mln_test_background_style_json, rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, idle_recorded, NULL, "the map never went idle"
  ));

  mln_msg_camera_update update = {0};
  update.mode = MLN_CAMERA_MODE_EASE;
  update.camera.zoom.present = true;
  update.camera.zoom.value = target_zoom;
  update.animation.duration_ms.present = true;
  update.animation.duration_ms.value = 100.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, animated_change_recorded, NULL,
    "the ease never reported its final camera change"
  ));
  // Events still queued when the map is destroyed have no snapshot to read, so
  // the checks cover the events drained while the map lived.
  recorder_drain();
  recorder_lock();
  atomic_store(&recorder.map, MLN_HANDLE_NULL);
  const size_t live_events = recorder.count;
  recorder_unlock();
  mln_test_render_fixture_destroy(&fixture);
  MLN_TEST_OK(mln_test_map_release(map));
  assert_recorder_complete();

  size_t loading_finished = 0;
  size_t idle = 0;
  const recorded_event* final_change = NULL;
  for (size_t index = 0; index < live_events; index += 1) {
    const recorded_event* event = &recorder.events[index];
    if (event->source != map) continue;
    switch (event->type) {
      case MLN_EVENT_KIND_MAP_LOADING_FINISHED:
        loading_finished += 1;
        TEST_ASSERT_TRUE(event->snapshot_read);
        TEST_ASSERT_TRUE(event->fully_loaded);
        break;
      case MLN_EVENT_KIND_MAP_IDLE:
        idle += 1;
        TEST_ASSERT_TRUE(event->snapshot_read);
        TEST_ASSERT_TRUE(event->fully_loaded);
        break;
      case MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE:
        final_change = event;
        break;
      default:
        break;
    }
  }
  TEST_ASSERT_GREATER_THAN_size_t(0, loading_finished);
  TEST_ASSERT_GREATER_THAN_size_t(0, idle);
  TEST_ASSERT_NOT_NULL(final_change);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_CHANGE_MODE_ANIMATED, final_change->camera_mode
  );
  TEST_ASSERT_TRUE(final_change->snapshot_read);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, target_zoom, final_change->zoom);

  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(a_command_queues_its_events_before_it_completes);
  RUN_TEST(a_failed_command_reports_the_generation_of_its_events);
  RUN_TEST(state_events_follow_a_snapshot_that_includes_them);
}
