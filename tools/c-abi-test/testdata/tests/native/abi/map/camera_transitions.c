// Camera commands publish an applied reply and an optional end notice.

#include "support/camera.h"
#include "support/frames.h"
#include "support/test_support.h"

typedef struct {
  mln_test_rpc rpc;
  mln_map map;
  bool replied;
  mln_status status;
  uint64_t generation;
  size_t ends_before_reply;
  size_t count;
  mln_msg_transition_end ends[12];
} stream;

static stream open_stream(mln_map map) {
  return (stream){.rpc = mln_test_rpc_open(), .map = map};
}

// Store owned values so a later drain may reuse the reply buffer.
static void drain(stream* s) {
  mln_reply* batch = &s->rpc.client.reply;
  MLN_TEST_OK(mln_mailbox_drain(s->rpc.mailbox, batch, NULL));
  mln_wire_reader reader = {batch->message.data, batch->message.length};
  uint64_t count;
  TEST_ASSERT_TRUE(mln_wire_read_u64(&reader, &count));
  for (uint64_t i = 0; i < count; ++i) {
    mln_msg_envelope envelope;
    TEST_ASSERT_TRUE(mln_wire_read_envelope(&reader, &envelope));
    if (envelope.correlation) {
      TEST_ASSERT_EQUAL_UINT64(1, envelope.correlation);
      TEST_ASSERT_FALSE(s->replied);
      s->replied = true;
      s->status = envelope.status;
      s->generation = envelope.generation;
      s->ends_before_reply = s->count;
      continue;
    }
    MLN_TEST_OK(envelope.status);
    mln_wire_reader message = {envelope.message.data, envelope.message.size};
    mln_view_notice notice;
    TEST_ASSERT_TRUE(mln_wire_read_notice(&message, &notice));
    TEST_ASSERT_EQUAL_size_t(0, message.length);
    TEST_ASSERT_EQUAL_UINT32(MLN_NOTICE_TRANSITION_END, notice.kind);
    const mln_msg_transition_end end = notice.data.transition_end_value;
    TEST_ASSERT_EQUAL_UINT64(s->map, end.map);
    TEST_ASSERT_TRUE(s->count < sizeof(s->ends) / sizeof(*s->ends));
    for (size_t j = 0; j < s->count; ++j)
      TEST_ASSERT_NOT_EQUAL(s->ends[j].token, end.token);
    s->ends[s->count++] = end;
  }
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
}

static bool received_reply(void* context) {
  stream* s = context;
  drain(s);
  return s->replied;
}

static uint64_t applied(stream* s, mln_status expected) {
  TEST_ASSERT_TRUE(mln_test_await(
    received_reply, s, mln_test_deadline_default(), "camera command reply"
  ));
  TEST_ASSERT_EQUAL_INT(expected, s->status);
  s->replied = false;
  return s->generation;
}

static uint64_t update(stream* s, mln_msg_camera_update change) {
  MLN_TEST_OK(mln_rpc_update_camera(
    &s->rpc.client, s->map, change, s->rpc.mailbox, 1, NULL
  ));
  return applied(s, MLN_STATUS_OK);
}

static void apply_delta(stream* s, mln_msg_camera_delta change) {
  MLN_TEST_OK(mln_rpc_apply_camera_delta(
    &s->rpc.client, s->map, change, s->rpc.mailbox, 1, NULL
  ));
  applied(s, MLN_STATUS_OK);
}

static uint64_t cancel(stream* s, mln_msg_option_u64 id) {
  MLN_TEST_OK(mln_rpc_cancel_camera_transitions(
    &s->rpc.client, s->map, id, s->rpc.mailbox, 1, NULL
  ));
  return applied(s, MLN_STATUS_OK);
}

static mln_msg_camera_update ease(
  double zoom, double duration_ms, uint64_t token
) {
  return (mln_msg_camera_update){
    .mode = MLN_CAMERA_MODE_EASE,
    .camera.zoom = {true, zoom},
    .animation.duration_ms = {true, duration_ms},
    .end_token = {true, token},
  };
}

static mln_msg_camera_update jump(double zoom) {
  return (mln_msg_camera_update){.camera.zoom = {true, zoom}};
}

static const mln_msg_camera_update initial_camera = {
  .camera = {
    .center = {true, {37.7749, -122.4194}},
    .zoom = {true, 11},
    .bearing = {true, 12},
    .pitch = {true, 30}
  }
};

static uint64_t ended(stream* s, uint64_t token, uint32_t outcome) {
  drain(s);
  for (size_t i = 0; i < s->count; ++i) {
    if (s->ends[i].token != token) continue;
    TEST_ASSERT_EQUAL_UINT32(outcome, s->ends[i].outcome);
    return s->ends[i].generation;
  }
  TEST_FAIL_MESSAGE("missing end notice");
  return 0;
}

static void close_stream(stream* s, size_t count) {
  drain(s);
  TEST_ASSERT_EQUAL_size_t(count, s->count);
  TEST_ASSERT_FALSE(s->replied);
  mln_test_rpc_close(&s->rpc);
}

static mln_view_map_snapshot snapshot(mln_map map) {
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_view_map_snapshot result = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &result, NULL));
  return result;
}

typedef struct {
  const mln_test_render_fixture* fixture;
  stream* events;
  size_t count;
  bool demand_pending;
} render_wait;

static bool transition_ended(void* context) {
  render_wait* wait = context;
  if (wait->demand_pending) {
    mln_test_frame_batch* batch = NULL;
    MLN_TEST_OK(mln_test_drain_frame_results(wait->fixture->map, &batch, NULL));
    if (!batch) return false;
    mln_test_free_frames(batch);
    wait->demand_pending = false;
  }
  drain(wait->events);
  if (wait->events->count >= wait->count) return true;
  mln_msg_frame_demand demand = {0};
  MLN_TEST_OK(mln_test_demand_frame(wait->fixture->map, demand, NULL));
  wait->demand_pending = true;
  return false;
}

static void render_until_ended(
  const mln_test_render_fixture* fixture, stream* s, size_t count
) {
  render_wait wait = {.fixture = fixture, .events = s, .count = count};
  MLN_TEST_OK(mln_test_render_step_until(
    fixture, transition_ended, &wait, mln_test_deadline_default(),
    "a camera end notice"
  ));
  TEST_ASSERT_FALSE(wait.demand_pending);
}

static bool did_change(const mln_view_runtime_event* event, void* context) {
  return event->payload.kind == MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE &&
         event->generation == *(const uint64_t*)context;
}

static void a_rendered_ease_completes_at_its_target(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_test_drain_all(runtime);
  stream s = open_stream(map);
  const uint64_t started = update(&s, ease(5, 20, 42));
  TEST_ASSERT_EQUAL_size_t(0, s.count);
  render_until_ended(&fixture, &s, 1);
  uint64_t generation = ended(&s, 42, MLN_TRANSITION_OUTCOME_COMPLETED);
  TEST_ASSERT_GREATER_THAN_UINT64(started, generation);
  TEST_ASSERT_GREATER_THAN_size_t(
    0, mln_test_drain_counting_matching(runtime, did_change, &generation)
  );
  const mln_view_map_snapshot result = snapshot(map);
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64(generation, result.generation);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 5, result.view.camera.zoom);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 5, mln_test_camera_state(map).camera.zoom);
  mln_msg_frame_demand demand = {.mode = MLN_DEMAND_MODE_FORCE};
  MLN_TEST_OK(mln_test_demand_frame(map, demand, NULL));
  mln_test_free_frames(mln_test_render_wait_for_results(&fixture));
  MLN_TEST_OK(mln_test_map_fence(map));
  close_stream(&s, 1);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void an_unobserved_animation_publishes_its_final_snapshot(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.event_mask.present = true;
  options.event_mask.value = MLN_EVENT_MASK_NONE;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  MLN_TEST_OK(mln_test_map_set_style_json(map, mln_test_background_style_json));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  stream s = open_stream(map);
  mln_msg_camera_update change = ease(5, 20, 0);
  change.end_token.present = false;
  const uint64_t started = update(&s, change);
  mln_view_map_snapshot initial = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &initial, NULL));
  TEST_ASSERT_TRUE(initial.transition_in_progress);

  // Each frame samples the animation, and the map publishes the sample
  // before the frame draws, so the snapshot after a frame tells whether
  // another has anything to show.
  mln_msg_frame_result result;
  mln_view_map_snapshot snapshot = {0};
  do {
    mln_msg_frame_demand demand = {0};
    demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
    MLN_TEST_OK(mln_test_demand_frame(fixture.map, demand, NULL));
    mln_test_frame_batch* batch = mln_test_render_wait_for_results(&fixture);
    result = mln_test_render_batch_result(batch, 0);
    mln_test_free_frames(batch);
    TEST_ASSERT_EQUAL_UINT32(
      MLN_FRAME_DISPOSITION_RENDERED, result.disposition
    );
    MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  } while (snapshot.transition_in_progress);

  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 5.0, snapshot.view.camera.zoom);
  TEST_ASSERT_FALSE(snapshot.transition_in_progress);
  TEST_ASSERT_GREATER_THAN_UINT64(started, snapshot.generation);
  TEST_ASSERT_GREATER_THAN_UINT64(
    initial.latest_render_update_generation,
    snapshot.latest_render_update_generation
  );
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64(
    result.map_update_generation, snapshot.latest_render_update_generation
  );

  close_stream(&s, 0);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}
static bool is_immediate_change(
  const mln_view_runtime_event* event, void* context
) {
  return event->payload.kind == MLN_EVENT_KIND_MAP_CAMERA_DID_CHANGE &&
         event->payload.data.map_camera_did_change_value.mode ==
           MLN_CAMERA_CHANGE_MODE_IMMEDIATE &&
         event->generation == *(const uint64_t*)context;
}

static void immediate_changes_end_before_the_applied_reply(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  mln_test_drain_all(runtime);
  mln_msg_camera_update changes[] = {
    jump(3),
    ease(4, 0, 1),
    {.mode = MLN_CAMERA_MODE_EASE, .camera.zoom = {true, 5}},
    {.mode = MLN_CAMERA_MODE_FLY,
     .camera.zoom = {true, 6},
     .animation = {
       .duration_ms = {true, 0},
       .min_zoom = {true, 1},
       .easing = {true, {0.25, 0.1, 0.25, 1}}
     }},
  };
  for (size_t i = 0; i < sizeof(changes) / sizeof(*changes); ++i) {
    changes[i].end_token = (mln_msg_option_u64){true, i};
    uint64_t generation = update(&s, changes[i]);
    TEST_ASSERT_EQUAL_size_t(i + 1, s.ends_before_reply);
    TEST_ASSERT_EQUAL_UINT64(
      generation, ended(&s, i, MLN_TRANSITION_OUTCOME_COMPLETED)
    );
    TEST_ASSERT_EQUAL_size_t(
      1, mln_test_drain_counting_matching(
           runtime, is_immediate_change, &generation
         )
    );
  }
  close_stream(&s, 4);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void transition_notices_are_independent_of_the_event_mask(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.event_mask = (mln_msg_option_u64){true, MLN_EVENT_MASK_NONE};
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  stream s = open_stream(map);
  update(&s, ease(6, 60000, UINT64_MAX));
  const uint64_t generation = update(&s, jump(3));
  TEST_ASSERT_EQUAL_UINT64(
    generation, ended(&s, UINT64_MAX, MLN_TRANSITION_OUTCOME_REPLACED)
  );
  close_stream(&s, 1);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_later_change_replaces_a_running_one(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  update(&s, initial_camera);
  update(&s, ease(18, 60000, 1));
  update(&s, ease(4, 60000, 2));
  ended(&s, 1, MLN_TRANSITION_OUTCOME_REPLACED);
  TEST_ASSERT_EQUAL_size_t(1, s.count);
  mln_msg_camera_update fly = ease(9, 60000, 3);
  fly.mode = MLN_CAMERA_MODE_FLY;
  fly.camera.center = (mln_msg_option_wire_lat_lng){true, {40, -74}};
  update(&s, fly);
  ended(&s, 2, MLN_TRANSITION_OUTCOME_REPLACED);
  mln_msg_camera_update jumped = jump(7);
  jumped.end_token = (mln_msg_option_u64){true, 4};
  update(&s, jumped);
  ended(&s, 3, MLN_TRANSITION_OUTCOME_REPLACED);
  ended(&s, 4, MLN_TRANSITION_OUTCOME_COMPLETED);
  TEST_ASSERT_FALSE(snapshot(map).transition_in_progress);

  // Replacing the zoom leaves the pan in progress.
  fly.mode = MLN_CAMERA_MODE_EASE;
  fly.end_token.value = 5;
  update(&s, fly);
  update(&s, jump(7));
  TEST_ASSERT_EQUAL_size_t(4, s.count);
  TEST_ASSERT_TRUE(snapshot(map).transition_in_progress);
  cancel(&s, (mln_msg_option_u64){0});
  ended(&s, 5, MLN_TRANSITION_OUTCOME_CANCELLED);
  update(&s, ease(18, 60000, 6));
  mln_msg_map_settings bounds = {.max_zoom = {true, 5}};
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, bounds, rpc.mailbox, 1, NULL)
  );
  ended(&s, 6, MLN_TRANSITION_OUTCOME_REPLACED);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 5, mln_test_camera_state(map).camera.zoom);
  close_stream(&s, 6);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void free_camera_options_and_a_constraining_resize_cancel(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  update(&s, initial_camera);
  update(&s, ease(18, 60000, 1));
  const mln_msg_free_camera_options placement = {
    .position = {true, {0.25, 0.25, 0.5}}
  };
  MLN_TEST_RPC_OK(mln_rpc_set_free_camera_options(
    &rpc.client, map, placement, rpc.mailbox, 1, NULL
  ));
  ended(&s, 1, MLN_TRANSITION_OUTCOME_CANCELLED);
  const mln_msg_map_settings viewport = {
    .constrain_mode = {true, MLN_CONSTRAIN_MODE_SCREEN}
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, viewport, rpc.mailbox, 1, NULL)
  );
  update(
    &s, (mln_msg_camera_update){
          .camera = {
            .center = {true, {0, 9}},
            .zoom = {true, 5},
            .bearing = {true, 0},
            .pitch = {true, 0}
          }
        }
  );
  const mln_msg_map_settings bounds = {
    .bounds = {
      true,
      {.kind = MLN_CAMERA_BOUNDS_BOUNDED,
       .data.bounded_value = {{-10, -10}, {10, 10}}}
    }
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, bounds, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 9, mln_test_camera_state(map).camera.center.longitude
  );
  update(
    &s, (mln_msg_camera_update){
          .mode = MLN_CAMERA_MODE_EASE,
          .camera.pitch = {true, 20},
          .animation.duration_ms = {true, 60000},
          .end_token = {true, 2}
        }
  );
  MLN_TEST_RPC_OK(
    mln_test_resize(map, (mln_msg_logical_extent){128, 64, 1}, &rpc)
  );
  ended(&s, 2, MLN_TRANSITION_OUTCOME_CANCELLED);
  TEST_ASSERT_TRUE(mln_test_camera_state(map).camera.center.longitude < 9);
  close_stream(&s, 2);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void cancellation_commits_and_leaves_the_camera_in_place(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  update(&s, initial_camera);
  update(&s, ease(18, 60000, 1));
  const uint64_t generation = cancel(&s, (mln_msg_option_u64){0});
  TEST_ASSERT_EQUAL_size_t(1, s.ends_before_reply);
  TEST_ASSERT_EQUAL_UINT64(
    generation, ended(&s, 1, MLN_TRANSITION_OUTCOME_CANCELLED)
  );
  const double settled = snapshot(map).view.camera.zoom;
  TEST_ASSERT_TRUE(settled < 18);
  cancel(&s, (mln_msg_option_u64){0});
  TEST_ASSERT_EQUAL_DOUBLE(settled, snapshot(map).view.camera.zoom);
  close_stream(&s, 1);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void cancelling_one_transition_id_ends_only_its_animations(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  update(&s, initial_camera);
  mln_msg_camera_update change = ease(18, 60000, 1);
  const mln_msg_option_u64 group = {true, UINT64_MAX};
  change.animation.transition_id = group;
  update(&s, change);
  change.camera = (mln_msg_camera_options){.pitch = {true, 50}};
  change.end_token.value = 2;
  update(&s, change);
  change.camera = (mln_msg_camera_options){.bearing = {true, 90}};
  change.end_token.value = 3;
  change.animation.transition_id.value = 7;
  update(&s, change);
  TEST_ASSERT_TRUE(snapshot(map).transition_in_progress);
  cancel(&s, group);
  ended(&s, 1, MLN_TRANSITION_OUTCOME_CANCELLED);
  ended(&s, 2, MLN_TRANSITION_OUTCOME_CANCELLED);
  const mln_view_map_snapshot result = snapshot(map);
  TEST_ASSERT_TRUE(result.view.camera.zoom < 18);
  TEST_ASSERT_TRUE(result.transition_in_progress);
  cancel(&s, (mln_msg_option_u64){true, 8});
  cancel(&s, group);
  TEST_ASSERT_EQUAL_DOUBLE(
    result.view.camera.zoom, snapshot(map).view.camera.zoom
  );
  TEST_ASSERT_EQUAL_size_t(2, s.count);
  update(&s, (mln_msg_camera_update){.camera.bearing = {true, 45}});
  ended(&s, 3, MLN_TRANSITION_OUTCOME_REPLACED);
  TEST_ASSERT_FALSE(snapshot(map).transition_in_progress);
  close_stream(&s, 3);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void an_animated_delta_reports_its_end_once(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  stream s = open_stream(map);
  const mln_msg_camera start = mln_test_camera_state(map).camera;
  mln_msg_camera_delta delta = {
    .offset = {true, {40, 0}},
    .scale = {true, 2},
    .animation.duration_ms = {true, 20},
    .end_token = {true, 1}
  };
  apply_delta(&s, delta);
  render_until_ended(&fixture, &s, 1);
  ended(&s, 1, MLN_TRANSITION_OUTCOME_COMPLETED);
  const mln_msg_camera result = mln_test_camera_state(map).camera;
  TEST_ASSERT_DOUBLE_WITHIN(1e-4, start.zoom + 1, result.zoom);
  TEST_ASSERT_TRUE(result.center.longitude < start.center.longitude);
  delta.animation.duration_ms.value = 60000;
  delta.end_token.value = 2;
  apply_delta(&s, delta);
  update(&s, jump(start.zoom));
  TEST_ASSERT_EQUAL_size_t(1, s.count);
  cancel(&s, (mln_msg_option_u64){0});
  ended(&s, 2, MLN_TRANSITION_OUTCOME_CANCELLED);
  close_stream(&s, 2);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void an_animated_delta_replaces_the_running_one(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  stream s = open_stream(map);
  mln_msg_camera_delta delta = {
    .scale = {true, 4},
    .animation.duration_ms = {true, 60000},
    .end_token = {true, 1}
  };
  apply_delta(&s, delta);
  const double zoom = mln_test_camera_state(map).camera.zoom;
  delta.animation.duration_ms.value = 20;
  delta.end_token.value = 2;
  apply_delta(&s, delta);
  ended(&s, 1, MLN_TRANSITION_OUTCOME_REPLACED);
  render_until_ended(&fixture, &s, 2);
  ended(&s, 2, MLN_TRANSITION_OUTCOME_COMPLETED);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-4, zoom + 2, mln_test_camera_state(map).camera.zoom
  );
  close_stream(&s, 2);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static bool has_end(void* context) {
  stream* s = context;
  drain(s);
  return s->count > 0;
}

static void a_map_release_or_dispose_ends_running_transitions(void) {
  mln_runtime runtime = mln_test_create_runtime();
  const mln_msg_create_map options = mln_test_map_options();
  for (int dispose = 0; dispose < 2; ++dispose) {
    mln_map map = 0;
    MLN_TEST_OK(mln_test_map_create_status(runtime, &options, &map));
    stream s = open_stream(map);
    update(&s, ease(6, 60000, 1));
    if (dispose) {
      MLN_TEST_OK(mln_handle_dispose(map, NULL));
      TEST_ASSERT_TRUE(
        mln_test_await(has_end, &s, mln_test_deadline_default(), "close notice")
      );
    } else {
      MLN_TEST_OK(
        mln_rpc_release_map(&s.rpc.client, map, s.rpc.mailbox, 1, NULL)
      );
      applied(&s, MLN_STATUS_OK);
      TEST_ASSERT_EQUAL_size_t(1, s.ends_before_reply);
    }
    TEST_ASSERT_EQUAL_UINT64(0, ended(&s, 1, MLN_TRANSITION_OUTCOME_CLOSED));
    close_stream(&s, 1);
  }
  mln_test_destroy_runtime(runtime);
}

static void a_rejected_command_publishes_nothing(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  mln_msg_camera_update bad = ease(4, 60000, 1);
  bad.mode = UINT32_MAX;
  MLN_TEST_INVALID(
    mln_rpc_update_camera(&s.rpc.client, map, bad, s.rpc.mailbox, 1, NULL)
  );
  const mln_msg_camera_delta invalid = {
    .scale = {true, -1}, .end_token = {true, 2}
  };
  MLN_TEST_INVALID(mln_rpc_apply_camera_delta(
    &s.rpc.client, map, invalid, s.rpc.mailbox, 1, NULL
  ));
  MLN_TEST_INVALID(mln_rpc_update_camera(
    &s.rpc.client, 0, ease(4, 60000, 3), s.rpc.mailbox, 1, NULL
  ));
  MLN_TEST_INVALID(mln_rpc_cancel_camera_transitions(
    &s.rpc.client, 0, (mln_msg_option_u64){0}, s.rpc.mailbox, 1, NULL
  ));
  MLN_TEST_OK(mln_test_map_fence(map));
  close_stream(&s, 0);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void cancelling_the_applied_reply_preserves_the_end_notice(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  mln_test_gate gate;
  mln_test_gate_init(&gate);
  TEST_ASSERT_TRUE(mln_test_park_map_worker(map, &gate));
  mln_msg_camera_update change = jump(9);
  change.end_token = (mln_msg_option_u64){true, 456};
  const mln_status submitted =
    mln_rpc_update_camera(&s.rpc.client, map, change, s.rpc.mailbox, 1, NULL);
  const mln_status cancelled =
    mln_rpc_cancel(&s.rpc.client, s.rpc.mailbox, 1, NULL);
  mln_test_gate_release(&gate);
  MLN_TEST_OK(submitted);
  MLN_TEST_OK(cancelled);
  applied(&s, MLN_STATUS_CANCELLED);
  TEST_ASSERT_EQUAL_size_t(0, s.ends_before_reply);
  TEST_ASSERT_TRUE(
    mln_test_await(has_end, &s, mln_test_deadline_default(), "end notice")
  );
  ended(&s, 456, MLN_TRANSITION_OUTCOME_COMPLETED);
  TEST_ASSERT_EQUAL_DOUBLE(9, mln_test_camera_state(map).camera.zoom);
  close_stream(&s, 1);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static const mln_msg_camera_fit fit_region = {
  .area = {
    .kind = MLN_FIT_AREA_BOUNDS, .data.bounds_value = {{35, -125}, {39, -115}}
  }
};

static void a_rendered_fit_ease_ends_where_the_query_fits(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  stream s = open_stream(map);
  const mln_msg_camera_options fit = mln_test_camera_for(map, fit_region);
  const mln_msg_fit_camera change = {
    .fit = fit_region,
    .mode = MLN_CAMERA_MODE_EASE,
    .animation.duration_ms = {true, 20},
    .end_token = {true, 1}
  };
  MLN_TEST_OK(
    mln_rpc_fit_camera(&s.rpc.client, map, change, s.rpc.mailbox, 1, NULL)
  );
  applied(&s, MLN_STATUS_OK);
  render_until_ended(&fixture, &s, 1);
  ended(&s, 1, MLN_TRANSITION_OUTCOME_COMPLETED);
  const mln_msg_camera camera = mln_test_camera_state(map).camera;
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, fit.center.value.latitude, camera.center.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, fit.center.value.longitude, camera.center.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, fit.zoom.value, camera.zoom);
  close_stream(&s, 1);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_failed_fit_ends_as_cancelled_without_moving(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  stream s = open_stream(map);
  mln_msg_fit_camera change = {.fit = fit_region, .end_token = {true, 1}};
  MLN_TEST_OK(
    mln_rpc_fit_camera(&s.rpc.client, map, change, s.rpc.mailbox, 1, NULL)
  );
  applied(&s, MLN_STATUS_OK);
  TEST_ASSERT_EQUAL_size_t(1, s.ends_before_reply);
  ended(&s, 1, MLN_TRANSITION_OUTCOME_COMPLETED);
  const mln_msg_camera fitted = mln_test_camera_state(map).camera;
  change.mode = MLN_CAMERA_MODE_EASE;
  change.fit.margin = (mln_msg_option_edge_insets){true, {.top = 64}};
  change.animation.duration_ms = (mln_msg_option_f64){true, 60000};
  change.end_token.value = 2;
  MLN_TEST_OK(
    mln_rpc_fit_camera(&s.rpc.client, map, change, s.rpc.mailbox, 1, NULL)
  );
  applied(&s, MLN_STATUS_INVALID_ARGUMENT);
  ended(&s, 2, MLN_TRANSITION_OUTCOME_CANCELLED);
  const mln_msg_camera after = mln_test_camera_state(map).camera;
  TEST_ASSERT_EQUAL_DOUBLE(fitted.zoom, after.zoom);
  TEST_ASSERT_EQUAL_DOUBLE(fitted.center.latitude, after.center.latitude);
  TEST_ASSERT_EQUAL_DOUBLE(fitted.center.longitude, after.center.longitude);
  close_stream(&s, 2);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(a_rendered_ease_completes_at_its_target);
  RUN_TEST(an_unobserved_animation_publishes_its_final_snapshot);
  RUN_TEST(immediate_changes_end_before_the_applied_reply);
  RUN_TEST(transition_notices_are_independent_of_the_event_mask);
  RUN_TEST(a_later_change_replaces_a_running_one);
  RUN_TEST(free_camera_options_and_a_constraining_resize_cancel);
  RUN_TEST(cancellation_commits_and_leaves_the_camera_in_place);
  RUN_TEST(cancelling_one_transition_id_ends_only_its_animations);
  RUN_TEST(an_animated_delta_reports_its_end_once);
  RUN_TEST(an_animated_delta_replaces_the_running_one);
  RUN_TEST(a_map_release_or_dispose_ends_running_transitions);
  RUN_TEST(a_rejected_command_publishes_nothing);
  RUN_TEST(cancelling_the_applied_reply_preserves_the_end_notice);
  RUN_TEST(a_rendered_fit_ease_ends_where_the_query_fits);
  RUN_TEST(a_failed_fit_ends_as_cancelled_without_moving);
}
