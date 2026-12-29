// A gesture recognizer's calls and the structs they pass: taps come back as
// events of the input that made them, a box-zoom drag reports its box, a
// drag's camera events report the parts it moves, deltas end with the
// platform's fling or a cancel, options out of range are rejected, and options
// resolve over the defaults.

#include <math.h>

#include "support/test_support.h"

static mln_msg_gesture_input pointer_down(uint32_t id, double x, double y) {
  return (mln_msg_gesture_input){
    .kind = MLN_GESTURE_INPUT_POINTER_DOWN,
    .data.pointer_down_value = {
      .id = id,
      .kind = MLN_POINTER_KIND_MOUSE,
      .position = {.x = x, .y = y},
      .drag_action = MLN_DRAG_ACTION_PAN,
    }
  };
}

static mln_msg_gesture_input pointer(
  uint32_t kind, uint32_t id, double x, double y
) {
  mln_msg_gesture_input input = {.kind = kind};
  const mln_msg_pointer moved = {.id = id, .position = {.x = x, .y = y}};
  if (kind == MLN_GESTURE_INPUT_POINTER_MOVE) {
    input.data.pointer_move_value = moved;
  } else {
    input.data.pointer_up_value = moved;
  }
  return input;
}

static mln_view_gesture_result handle(
  mln_rpc_client* client, uint64_t recognizer, mln_msg_gesture_input input,
  double time_ms
) {
  mln_view_gesture_result result;
  const mln_msg_handle_gesture request = {.input = input, .time_ms = time_ms};
  MLN_TEST_OK(
    mln_rpc_handle_gesture(client, recognizer, request, &result, NULL)
  );
  return result;
}

static mln_msg_gesture_event read_event(mln_wire_sequence* events) {
  mln_msg_gesture_event event;
  TEST_ASSERT_TRUE(mln_wire_read_gesture_event(&events->items, &event));
  return event;
}

static void taps_and_box_zooms_come_back_in_results(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));

  mln_view_gesture_result result =
    handle(&client, recognizer, pointer_down(1, 20, 20), 0);
  TEST_ASSERT_TRUE(result.handled);
  result = handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_UP, 1, 20, 20), 50
  );
  TEST_ASSERT_EQUAL_size_t(1, result.events.count);
  const mln_msg_gesture_event tap = read_event(&result.events);
  TEST_ASSERT_EQUAL_UINT32(MLN_GESTURE_EVENT_TAP, tap.kind);
  TEST_ASSERT_EQUAL_UINT32(1, tap.data.tap_value.id);
  TEST_ASSERT_EQUAL_DOUBLE(20.0, tap.data.tap_value.position.x);

  handle(&client, recognizer, pointer_down(1, 20, 20), 100);
  result = handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_UP, 1, 20, 20), 150
  );
  TEST_ASSERT_EQUAL_size_t(2, result.events.count);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_GESTURE_EVENT_TAP, read_event(&result.events).kind
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_GESTURE_EVENT_DOUBLE_TAP, read_event(&result.events).kind
  );
  TEST_ASSERT_EQUAL_size_t(0, result.events.items.length);

  mln_msg_gesture_input box = pointer_down(2, 10, 10);
  box.data.pointer_down_value.drag_action = MLN_DRAG_ACTION_BOX_ZOOM;
  handle(&client, recognizer, box, 1000);
  result = handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_MOVE, 2, 40, 30),
    1016
  );
  TEST_ASSERT_TRUE(result.box_zoom.present);
  TEST_ASSERT_EQUAL_DOUBLE(10.0, result.box_zoom.value.min.x);
  TEST_ASSERT_EQUAL_DOUBLE(40.0, result.box_zoom.value.max.x);
  mln_msg_gesture_input cancel = {.kind = MLN_GESTURE_INPUT_POINTER_CANCEL};
  cancel.data.pointer_cancel_value = 2;
  result = handle(&client, recognizer, cancel, 1032);
  TEST_ASSERT_FALSE(result.box_zoom.present);

  mln_rpc_close(&client);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static bool is_gesture_change(
  const mln_view_runtime_event* event, void* context
) {
  mln_view_runtime_event* out = context;
  if (
    event->payload.kind != MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE ||
    event->payload.data.map_camera_did_change_value.source !=
      MLN_CAMERA_CHANGE_SOURCE_GESTURE
  ) {
    return false;
  }
  *out = *event;
  return true;
}

static bool is_motion_state(
  const mln_view_runtime_event* event, void* context
) {
  const mln_msg_camera_motion* want = context;
  if (event->payload.kind != MLN_EVENT_KIND_MAP_CAMERA_MOTION_CHANGED) {
    return false;
  }
  const mln_msg_camera_motion got =
    event->payload.data.map_camera_motion_changed_value;
  return got.gesture_in_progress == want->gesture_in_progress &&
         got.transition_in_progress == want->transition_in_progress;
}

static void a_drag_reports_that_it_pans(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));
  mln_test_drain_all(runtime);

  handle(&client, recognizer, pointer_down(1, 20, 20), 0);
  handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_MOVE, 1, 60, 20), 16
  );
  mln_view_runtime_event change = {0};
  TEST_ASSERT_TRUE(mln_test_await_event_matching(
    runtime, is_gesture_change, &change, mln_test_deadline_default()
  ));
  const mln_msg_camera_change pan =
    change.payload.data.map_camera_did_change_value;
  TEST_ASSERT_TRUE(pan.pan);
  TEST_ASSERT_FALSE(pan.zoom || pan.bearing || pan.pitch);
  TEST_ASSERT_TRUE(
    change.payload.data.map_camera_did_change_value.gesture_in_progress
  );
  TEST_ASSERT_FALSE(
    change.payload.data.map_camera_did_change_value.transition_in_progress
  );

  // Lifting after a pause (no fling) ends the gesture via a motion event.
  handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_UP, 1, 60, 20), 500
  );
  mln_msg_camera_motion idle = {
    .gesture_in_progress = false, .transition_in_progress = false
  };
  TEST_ASSERT_TRUE(mln_test_await_event_matching(
    runtime, is_motion_state, &idle, mln_test_deadline_default()
  ));

  mln_rpc_close(&client);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void deltas_end_with_a_fling_or_a_cancel(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));

  mln_msg_gesture_input delta = {.kind = MLN_GESTURE_INPUT_DELTA};
  delta.data.delta_value.motion.pan.x = 10.0;
  TEST_ASSERT_TRUE(handle(&client, recognizer, delta, 0).handled);
  mln_msg_gesture_input end = {.kind = MLN_GESTURE_INPUT_DELTA_END};
  end.data.delta_end_value.present = true;
  end.data.delta_end_value.value.pan.x = 1000.0;
  TEST_ASSERT_TRUE(handle(&client, recognizer, end, 16).handled);

  // A cancel carries nothing, and with nothing under way does nothing.
  const mln_msg_gesture_input cancel = {.kind = MLN_GESTURE_INPUT_DELTA_CANCEL};
  TEST_ASSERT_FALSE(handle(&client, recognizer, cancel, 32).handled);
  end.data.delta_end_value.value.zoom = NAN;
  mln_view_gesture_result result;
  MLN_TEST_INVALID(mln_rpc_handle_gesture(
    &client, recognizer, (mln_msg_handle_gesture){.input = end, .time_ms = 48},
    &result, NULL
  ));

  mln_rpc_close(&client);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void options_out_of_range_are_rejected(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));
  mln_msg_gesture_options options = {
    .tap_drag = {
      .present = true,
      .value = {
        .zoom_per_px = {.present = true, .value = -1.0 / 128.0},
        .anchor = {.present = true, .value = 2},
      }
    },
  };
  MLN_TEST_INVALID(
    mln_rpc_set_gesture_options(&client, recognizer, options, NULL)
  );
  options.tap_drag.value.anchor.value = MLN_GESTURE_ANCHOR_FOCAL_POINT;
  MLN_TEST_OK(mln_rpc_set_gesture_options(&client, recognizer, options, NULL));

  options.metrics.present = true;
  options.metrics.value.touch_slop.present = true;
  options.metrics.value.touch_slop.value = -1.0;
  MLN_TEST_INVALID(
    mln_rpc_set_gesture_options(&client, recognizer, options, NULL)
  );
  options.metrics.value.touch_slop.value = 10.0;
  MLN_TEST_OK(mln_rpc_set_gesture_options(&client, recognizer, options, NULL));

  mln_rpc_close(&client);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void deferred_drag_waits_for_a_decision(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));
  mln_test_drain_all(runtime);

  mln_msg_gesture_input down = pointer_down(1, 20, 20);
  down.data.pointer_down_value.drag_action = MLN_DRAG_ACTION_DEFER;
  TEST_ASSERT_FALSE(
    handle(&client, recognizer, down, 0).pointer_gesture_active
  );
  mln_view_gesture_result pending = handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_MOVE, 1, 60, 20), 16
  );
  TEST_ASSERT_FALSE(pending.pointer_gesture_active);
  TEST_ASSERT_EQUAL_size_t(1, pending.events.count);
  const mln_msg_gesture_event drag = read_event(&pending.events);
  TEST_ASSERT_EQUAL_UINT32(MLN_GESTURE_EVENT_DRAG_PENDING, drag.kind);
  TEST_ASSERT_EQUAL_UINT32(1, drag.data.drag_pending_value.id);
  TEST_ASSERT_EQUAL_DOUBLE(20.0, drag.data.drag_pending_value.origin.x);
  TEST_ASSERT_EQUAL_DOUBLE(60.0, drag.data.drag_pending_value.position.x);

  mln_msg_gesture_input invalid = {
    .kind = MLN_GESTURE_INPUT_DRAG_DECISION,
  };
  invalid.data.drag_decision_value = (mln_msg_drag_decision){
    .id = 1,
    .drag_action = MLN_DRAG_ACTION_DEFER,
  };
  mln_view_gesture_result result;
  MLN_TEST_INVALID(mln_rpc_handle_gesture(
    &client, recognizer,
    (mln_msg_handle_gesture){.input = invalid, .time_ms = 20}, &result, NULL
  ));

  mln_msg_gesture_input decide = {
    .kind = MLN_GESTURE_INPUT_DRAG_DECISION,
  };
  decide.data.drag_decision_value = (mln_msg_drag_decision){
    .id = 1,
    .drag_action = MLN_DRAG_ACTION_PAN,
  };
  mln_view_gesture_result decided = handle(&client, recognizer, decide, 24);
  TEST_ASSERT_TRUE(decided.handled);
  TEST_ASSERT_TRUE(decided.pointer_gesture_active);
  mln_view_runtime_event change = {0};
  TEST_ASSERT_TRUE(mln_test_await_event_matching(
    runtime, is_gesture_change, &change, mln_test_deadline_default()
  ));
  TEST_ASSERT_TRUE(change.payload.data.map_camera_did_change_value.pan);
  TEST_ASSERT_FALSE(handle(
                      &client, recognizer,
                      pointer(MLN_GESTURE_INPUT_POINTER_UP, 1, 60, 20), 40
  )
                      .pointer_gesture_active);

  mln_rpc_close(&client);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void confirm_tap_reports_single_tap_immediately(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  uint64_t recognizer;
  MLN_TEST_OK(mln_rpc_create_gesture_recognizer(
    &client, map, (mln_msg_gesture_options){0}, &recognizer, NULL
  ));

  handle(&client, recognizer, pointer_down(1, 20, 20), 0);
  mln_view_gesture_result lifted = handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_UP, 1, 20, 20), 50
  );
  TEST_ASSERT_EQUAL_size_t(1, lifted.events.count);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_GESTURE_EVENT_TAP, read_event(&lifted.events).kind
  );
  TEST_ASSERT_EQUAL_UINT32(MLN_NEXT_TICK_AT, lifted.next_tick.kind);

  mln_msg_gesture_input confirm = {
    .kind = MLN_GESTURE_INPUT_CONFIRM_TAP,
  };
  confirm.data.confirm_tap_value = 1;
  mln_view_gesture_result confirmed = handle(&client, recognizer, confirm, 60);
  TEST_ASSERT_TRUE(confirmed.handled);
  TEST_ASSERT_EQUAL_UINT32(MLN_NEXT_TICK_NONE, confirmed.next_tick.kind);
  TEST_ASSERT_EQUAL_size_t(1, confirmed.events.count);
  const mln_msg_gesture_event single = read_event(&confirmed.events);
  TEST_ASSERT_EQUAL_UINT32(MLN_GESTURE_EVENT_SINGLE_TAP, single.kind);
  TEST_ASSERT_EQUAL_UINT32(1, single.data.single_tap_value.id);
  TEST_ASSERT_EQUAL_DOUBLE(20.0, single.data.single_tap_value.position.x);

  // A quick second tap does not pair with the confirmed tap.
  handle(&client, recognizer, pointer_down(2, 20, 20), 100);
  mln_view_gesture_result second = handle(
    &client, recognizer, pointer(MLN_GESTURE_INPUT_POINTER_UP, 2, 20, 20), 150
  );
  TEST_ASSERT_EQUAL_size_t(1, second.events.count);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_GESTURE_EVENT_TAP, read_event(&second.events).kind
  );

  mln_rpc_close(&client);
  mln_handle_dispose(recognizer, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void options_resolve_over_the_defaults(void) {
  mln_rpc_client client = {0};
  mln_msg_gesture_settings settings;
  MLN_TEST_OK(mln_rpc_resolve_gesture_options(
    &client, (mln_msg_gesture_options){0}, &settings, NULL
  ));
  TEST_ASSERT_TRUE(settings.axes.pan);
  TEST_ASSERT_TRUE(settings.axes.zoom);
  TEST_ASSERT_TRUE(settings.axes.bearing);
  TEST_ASSERT_TRUE(settings.axes.pitch);
  TEST_ASSERT_EQUAL_DOUBLE(8.0, settings.metrics.touch_slop);

  const mln_msg_gesture_options options = {
    .axes = {.present = true, .value.zoom = {.present = true, .value = false}},
    .box_zoom = {
      .present = true, .value.duration_ms = {.present = true, .value = 250.0}
    },
  };
  MLN_TEST_OK(
    mln_rpc_resolve_gesture_options(&client, options, &settings, NULL)
  );
  TEST_ASSERT_TRUE(settings.axes.pan);
  TEST_ASSERT_FALSE(settings.axes.zoom);
  TEST_ASSERT_EQUAL_DOUBLE(250.0, settings.box_zoom.duration_ms);
  mln_rpc_close(&client);
}

MLN_TEST_GROUP {
  RUN_TEST(taps_and_box_zooms_come_back_in_results);
  RUN_TEST(a_drag_reports_that_it_pans);
  RUN_TEST(deltas_end_with_a_fling_or_a_cancel);
  RUN_TEST(options_out_of_range_are_rejected);
  RUN_TEST(deferred_drag_waits_for_a_decision);
  RUN_TEST(confirm_tap_reports_single_tap_immediately);
  RUN_TEST(options_resolve_over_the_defaults);
}
