// Map option commands, resize, and the generations their commits publish.

#include <math.h>

#include "support/style.h"
#include "support/test_support.h"
#include "support/view.h"

static mln_view_map_snapshot read_snapshot(mln_map map) {
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  return snapshot;
}

static mln_view_map_snapshot place_camera(
  mln_map map, mln_msg_free_camera_options options, uint64_t* previous
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_set_free_camera_options(
    &rpc.client, map, options, rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  TEST_ASSERT_GREATER_THAN_UINT64(*previous, rpc.reply.generation);
  *previous = rpc.reply.generation;
  mln_test_rpc_close(&rpc);
  const mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64(*previous, snapshot.generation);
  return snapshot;
}

static mln_view_map_snapshot commit_settings(
  mln_map map, mln_msg_map_settings settings, uint64_t* previous,
  const char* label
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK_MESSAGE(
    mln_rpc_set_map_settings(&rpc.client, map, settings, rpc.mailbox, 1, NULL),
    label
  );
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK_MESSAGE(rpc.reply.status, label);
  const uint64_t committed = rpc.reply.generation;
  mln_test_rpc_close(&rpc);
  TEST_ASSERT_GREATER_THAN_UINT64_MESSAGE(*previous, committed, label);
  *previous = committed;
  const mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64_MESSAGE(
    committed, snapshot.generation, label
  );
  return snapshot;
}

// Every enum value is committed once, so each mapping to MapLibre and back is
// exercised. The free camera precedes the constraints, which would move its
// position.
static void every_option_command_round_trips_through_the_snapshot(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = read_snapshot(map);
  uint64_t previous = snapshot.generation;

  const mln_msg_view_north orientations[] = {
    MLN_VIEW_NORTH_RIGHT, MLN_VIEW_NORTH_DOWN, MLN_VIEW_NORTH_LEFT,
    MLN_VIEW_NORTH_UP
  };
  for (size_t i = 0; i < sizeof(orientations) / sizeof(*orientations); ++i) {
    const mln_msg_map_settings settings = {
      .north_orientation = {true, orientations[i]}
    };
    snapshot = commit_settings(map, settings, &previous, "north orientation");
    TEST_ASSERT_EQUAL_UINT32(
      orientations[i], snapshot.view.viewport.north_orientation
    );
  }
  const mln_msg_constrain_mode modes[] = {
    MLN_CONSTRAIN_MODE_NONE, MLN_CONSTRAIN_MODE_WIDTH_AND_HEIGHT,
    MLN_CONSTRAIN_MODE_SCREEN, MLN_CONSTRAIN_MODE_HEIGHT_ONLY
  };
  for (size_t i = 0; i < sizeof(modes) / sizeof(*modes); ++i) {
    const mln_msg_map_settings settings = {.constrain_mode = {true, modes[i]}};
    snapshot = commit_settings(map, settings, &previous, "constrain mode");
    TEST_ASSERT_EQUAL_UINT32(modes[i], snapshot.camera_settings.constrain_mode);
  }
  mln_msg_map_settings viewport = {0};
  viewport.padding.present = true;
  viewport.frustum_offset.present = true;
  viewport.padding.value = (mln_msg_edge_insets){4.0, 3.0, 2.0, 1.0};
  viewport.frustum_offset.value = (mln_msg_edge_insets){1.0, 2.0, 3.0, 4.0};
  snapshot =
    commit_settings(map, viewport, &previous, "padding and frustum offset");
  TEST_ASSERT_EQUAL_MEMORY(
    &viewport.padding.value, &snapshot.view.viewport.padding,
    sizeof(viewport.padding.value)
  );
  TEST_ASSERT_EQUAL_MEMORY(
    &viewport.frustum_offset.value, &snapshot.view.viewport.frustum_offset,
    sizeof(viewport.frustum_offset.value)
  );
  // Ground clamping is on and globe pan mode is turntable by default, so the
  // first pass flips each. Each changes only when set, and the frustum
  // offset stays.
  TEST_ASSERT_TRUE(snapshot.view.viewport.center_clamped_to_ground);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_GLOBE_PAN_MODE_TURNTABLE, snapshot.camera_settings.globe_pan_mode
  );
  for (size_t pass = 0; pass < 2; pass += 1) {
    const bool clamped = pass != 0;
    const mln_msg_globe_pan_mode next_mode =
      pass == 0 ? MLN_GLOBE_PAN_MODE_TRACKBALL : MLN_GLOBE_PAN_MODE_TURNTABLE;
    const mln_msg_globe_pan_mode prev_mode =
      pass == 0 ? MLN_GLOBE_PAN_MODE_TURNTABLE : MLN_GLOBE_PAN_MODE_TRACKBALL;
    mln_msg_map_settings flags = {.center_clamped_to_ground = {true, clamped}};
    snapshot =
      commit_settings(map, flags, &previous, "center clamped to ground");
    TEST_ASSERT_EQUAL(clamped, snapshot.view.viewport.center_clamped_to_ground);
    TEST_ASSERT_EQUAL_UINT32(
      prev_mode, snapshot.camera_settings.globe_pan_mode
    );
    // The map draws Mercator, so the setting changes only the snapshot.
    flags = (mln_msg_map_settings){.globe_pan_mode = {true, next_mode}};
    snapshot = commit_settings(map, flags, &previous, "globe pan mode");
    TEST_ASSERT_EQUAL_UINT32(
      next_mode, snapshot.camera_settings.globe_pan_mode
    );
    TEST_ASSERT_EQUAL(clamped, snapshot.view.viewport.center_clamped_to_ground);
    TEST_ASSERT_FALSE(snapshot.globe_rendering);
    TEST_ASSERT_EQUAL_MEMORY(
      &viewport.frustum_offset.value, &snapshot.view.viewport.frustum_offset,
      sizeof(viewport.frustum_offset.value)
    );
  }

  TEST_ASSERT_EQUAL_DOUBLE(2.5, snapshot.tile.lod_zoom_tolerance);
  mln_msg_map_settings tile = {0};
  tile.prefetch_zoom_delta.present = true;
  tile.lod_zoom_tolerance.present = true;
  tile.lod_zoom_shift.present = true;
  tile.prefetch_zoom_delta.value = 3;
  tile.lod_zoom_tolerance.value = 1.5;
  tile.lod_zoom_shift.value = -1.25;
  for (size_t pass = 0; pass < 2; pass += 1) {
    snapshot = commit_settings(map, tile, &previous, "tile options");
    TEST_ASSERT_EQUAL_UINT32(
      tile.prefetch_zoom_delta.value, snapshot.tile.prefetch_zoom_delta
    );
    TEST_ASSERT_EQUAL_DOUBLE(
      tile.lod_zoom_tolerance.value, snapshot.tile.lod_zoom_tolerance
    );
    TEST_ASSERT_EQUAL_DOUBLE(
      tile.lod_zoom_shift.value, snapshot.tile.lod_zoom_shift
    );
    tile.prefetch_zoom_delta.present = false;
    tile.lod_zoom_shift.present = false;
    tile.lod_zoom_tolerance.value = 0.0;
  }

  mln_msg_map_settings camera_projection = {0};
  camera_projection.camera_projection.present = true;
  camera_projection.camera_projection.value = (mln_msg_camera_projection){
    .kind = MLN_CAMERA_PROJECTION_OBLIQUE,
    .data.oblique_value = {.x = 0.25, .y = -0.125},
  };
  for (size_t pass = 0; pass < 2; pass += 1) {
    snapshot =
      commit_settings(map, camera_projection, &previous, "camera projection");
    TEST_ASSERT_EQUAL_UINT32(
      camera_projection.camera_projection.value.kind,
      snapshot.view.viewport.camera_projection.kind
    );
    if (pass == 0) {
      TEST_ASSERT_EQUAL_DOUBLE(
        0.25, snapshot.view.viewport.camera_projection.data.oblique_value.x
      );
      TEST_ASSERT_EQUAL_DOUBLE(
        -0.125, snapshot.view.viewport.camera_projection.data.oblique_value.y
      );
    }
    camera_projection.camera_projection.value = (mln_msg_camera_projection){
      .kind = MLN_CAMERA_PROJECTION_PERSPECTIVE,
    };
  }

  // Free-camera orientation rotates freely once bearing is unconstrained.
  mln_msg_map_settings free_bearing = {
    .bearing_limit = {true, {.kind = MLN_BEARING_LIMIT_FREE}},
  };
  snapshot = commit_settings(
    map, free_bearing, &previous, "free bearing before orientation"
  );
  // MapLibre renormalizes the altitude of a free-camera position, so only the
  // ground position round-trips. The orientation is a quarter turn about the
  // vertical axis.
  mln_msg_free_camera_options free_camera = {
    .position = {true, {0.25, 0.25, 0.5}}
  };
  snapshot = place_camera(map, free_camera, &previous);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 0.25, snapshot.free_camera.position.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 0.25, snapshot.free_camera.position.y);
  TEST_ASSERT_GREATER_THAN_DOUBLE(0.0, snapshot.free_camera.position.z);
  free_camera = (mln_msg_free_camera_options){
    .orientation = {true, {0.0, 0.0, 0.7071067811865476, 0.7071067811865476}}
  };
  snapshot = place_camera(map, free_camera, &previous);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 0.0, snapshot.free_camera.orientation.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 0.0, snapshot.free_camera.orientation.y);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, free_camera.orientation.value.z, snapshot.free_camera.orientation.z
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, free_camera.orientation.value.w, snapshot.free_camera.orientation.w
  );

  mln_msg_map_settings bounds = {0};
  bounds.min_zoom.present = true;
  bounds.max_zoom.present = true;
  bounds.min_pitch.present = true;
  bounds.max_pitch.present = true;
  bounds.bearing_limit.present = true;
  bounds.min_zoom.value = 2.0;
  bounds.max_zoom.value = 15.0;
  bounds.min_pitch.value = 10.0;
  bounds.max_pitch.value = (mln_msg_pitch_limit){
    .kind = MLN_PITCH_LIMIT_FIXED,
    .data.fixed_value = 45.0,
  };
  bounds.bearing_limit.value = (mln_msg_bearing_limit){
    .kind = MLN_BEARING_LIMIT_LOCKED_BELOW,
    .data.locked_below_value = {.min_zoom = 6.0, .bearing = 15.0},
  };
  snapshot =
    commit_settings(map, bounds, &previous, "zoom, pitch, and bearing limits");
  TEST_ASSERT_EQUAL_DOUBLE(2.0, snapshot.camera_settings.min_zoom);
  TEST_ASSERT_EQUAL_DOUBLE(15.0, snapshot.camera_settings.max_zoom);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 10.0, snapshot.camera_settings.min_pitch);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_PITCH_LIMIT_FIXED, snapshot.camera_settings.max_pitch.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 45.0, snapshot.camera_settings.max_pitch.data.fixed_value
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_BEARING_LIMIT_LOCKED_BELOW, snapshot.camera_settings.bearing_limit.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 6.0,
    snapshot.camera_settings.bearing_limit.data.locked_below_value.min_zoom
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 15.0,
    snapshot.camera_settings.bearing_limit.data.locked_below_value.bearing
  );
  bounds = (mln_msg_map_settings){0};
  bounds.max_pitch.present = true;
  bounds.bearing_limit.present = true;
  bounds.max_pitch.value = (mln_msg_pitch_limit){
    .kind = MLN_PITCH_LIMIT_CURVE,
    .data.curve_value = {
      .low_zoom = 4.0,
      .high_zoom = 14.0,
      .low_pitch = 10.0,
      .high_pitch = 55.0,
      .curve = {0.25, 0.1, 0.25, 1.0}
    },
  };
  bounds.bearing_limit.value = (mln_msg_bearing_limit){
    .kind = MLN_BEARING_LIMIT_LOCKED,
    .data.locked_value = 90.0,
  };
  snapshot =
    commit_settings(map, bounds, &previous, "curved pitch and locked bearing");
  TEST_ASSERT_EQUAL_UINT32(
    MLN_PITCH_LIMIT_CURVE, snapshot.camera_settings.max_pitch.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 4.0, snapshot.camera_settings.max_pitch.data.curve_value.low_zoom
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 14.0, snapshot.camera_settings.max_pitch.data.curve_value.high_zoom
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 10.0, snapshot.camera_settings.max_pitch.data.curve_value.low_pitch
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 55.0, snapshot.camera_settings.max_pitch.data.curve_value.high_pitch
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.25, snapshot.camera_settings.max_pitch.data.curve_value.curve.x1
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.1, snapshot.camera_settings.max_pitch.data.curve_value.curve.y1
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.25, snapshot.camera_settings.max_pitch.data.curve_value.curve.x2
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 1.0, snapshot.camera_settings.max_pitch.data.curve_value.curve.y2
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_BEARING_LIMIT_LOCKED, snapshot.camera_settings.bearing_limit.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 90.0, snapshot.camera_settings.bearing_limit.data.locked_value
  );
  bounds = (mln_msg_map_settings){0};
  bounds.bearing_limit.present = true;
  bounds.bearing_limit.value = (mln_msg_bearing_limit){
    .kind = MLN_BEARING_LIMIT_FREE,
  };
  snapshot = commit_settings(map, bounds, &previous, "free bearing");
  TEST_ASSERT_EQUAL_UINT32(
    MLN_BEARING_LIMIT_FREE, snapshot.camera_settings.bearing_limit.kind
  );
  // Default elasticity is enabled on a fresh map.
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.75, snapshot.camera_settings.elasticity.zoom.max_overscroll
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 12.0, snapshot.camera_settings.elasticity.pitch.max_overscroll
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 15.0, snapshot.camera_settings.elasticity.bearing.max_overscroll
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 120.0, snapshot.camera_settings.elasticity.pan.max_overscroll
  );
  bounds = (mln_msg_map_settings){0};
  bounds.elasticity.present = true;
  bounds.elasticity.value = (mln_msg_camera_elasticity){
    .zoom =
      {.max_overscroll = 0.5,
       .resistance = 0.6,
       .response_ms = 280,
       .damping_ratio = 0.9},
    .pitch =
      {.max_overscroll = 8.0,
       .resistance = 0.4,
       .response_ms = 350,
       .damping_ratio = 1.0},
    .bearing = {0},
    .pan = {
      .max_overscroll = 90.0,
      .resistance = 0.5,
      .response_ms = 300,
      .damping_ratio = 1.0
    },
  };
  snapshot = commit_settings(map, bounds, &previous, "custom elasticity");
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.5, snapshot.camera_settings.elasticity.zoom.max_overscroll
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.6, snapshot.camera_settings.elasticity.zoom.resistance
  );
  TEST_ASSERT_EQUAL_UINT64(
    280, snapshot.camera_settings.elasticity.zoom.response_ms
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.9, snapshot.camera_settings.elasticity.zoom.damping_ratio
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 8.0, snapshot.camera_settings.elasticity.pitch.max_overscroll
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 0.0, snapshot.camera_settings.elasticity.bearing.max_overscroll
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 90.0, snapshot.camera_settings.elasticity.pan.max_overscroll
  );
  bounds = (mln_msg_map_settings){0};
  bounds.bounds.present = true;
  bounds.bounds.value = (mln_msg_camera_bounds){
    .kind = MLN_CAMERA_BOUNDS_BOUNDED,
    .data.bounded_value = {{-45, -120}, {45, 120}}
  };
  snapshot = commit_settings(map, bounds, &previous, "geographic bounds");
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_BOUNDS_BOUNDED, snapshot.camera_settings.bounds.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, -45.0,
    snapshot.camera_settings.bounds.data.bounded_value.southwest.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, -120.0,
    snapshot.camera_settings.bounds.data.bounded_value.southwest.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 45.0,
    snapshot.camera_settings.bounds.data.bounded_value.northeast.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, 120.0,
    snapshot.camera_settings.bounds.data.bounded_value.northeast.longitude
  );
  bounds = (mln_msg_map_settings){
    .bounds = {true, {.kind = MLN_CAMERA_BOUNDS_UNBOUNDED}}
  };
  snapshot = commit_settings(map, bounds, &previous, "unbounded");
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_BOUNDS_UNBOUNDED, snapshot.camera_settings.bounds.kind
  );

  const uint64_t camera_events =
    MLN_EVENT_MASK_MAP_CAMERA_DID_CHANGE | MLN_EVENT_MASK_MAP_STYLE_LOADED;
  snapshot = commit_settings(
    map, (mln_msg_map_settings){.event_mask = {true, camera_events}}, &previous,
    "event mask"
  );
  TEST_ASSERT_EQUAL_UINT64(camera_events, snapshot.event_mask);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void invalid_settings_leave_the_map_unchanged(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  static const mln_msg_map_settings invalid[] = {
    {.north_orientation = {true, 99}},
    {.padding = {true, {.bottom = -1}}},
    {.padding_keep = {true, 99}},
    {.frustum_offset = {true, {.bottom = INFINITY}}},
    {.frustum_offset = {true, {.left = -1}}},
    {.prefetch_zoom_delta = {true, 256}},
    {.lod_zoom_shift = {true, NAN}},
    {.lod_zoom_tolerance = {true, -1}},
    {.camera_projection =
       {true,
        {.kind = MLN_CAMERA_PROJECTION_OBLIQUE,
         .data.oblique_value = {NAN, 0}}}},
    {.camera_projection = {true, {.kind = 99}}},
    {.event_mask = {true, UINT64_MAX}},
    {.transition_easing = {true, {1.5, 0, 0.5, 1}}},
    {.clear_color = {true, {0.25f, 0.5f, 1.5f, 1}}},
    {.clear_color = {true, {NAN, 0, 0, 1}}},
    {.max_pitch = {true, {.kind = 99}}},
    {.max_pitch =
       {true,
        {.kind = MLN_PITCH_LIMIT_CURVE,
         .data.curve_value = {.low_zoom = 10, .high_zoom = 5}}}},
    {.max_pitch =
       {
         true,
         {.kind = MLN_PITCH_LIMIT_CURVE,
          .data.curve_value =
            {.low_zoom = 5, .high_zoom = 10, .low_pitch = 45, .high_pitch = 10}}
       }},
    {.bearing_limit = {true, {.kind = 99}}},
    {.bearing_limit =
       {true, {.kind = MLN_BEARING_LIMIT_LOCKED, .data.locked_value = NAN}}},
    {.globe_pan_mode = {true, 99}},
    {.elasticity = {true, {.zoom = {.max_overscroll = -1}}}},
    {.elasticity =
       {
         true,
         {.pitch = {.max_overscroll = 1, .resistance = 0.5, .damping_ratio = 1}}
       }},
    {.min_pitch = {true, 45},
     .max_pitch =
       {true, {.kind = MLN_PITCH_LIMIT_FIXED, .data.fixed_value = 30}}},
    {.bounds_animation = {true, {.duration_ms = {true, -1}}}}
  };
  for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) {
    MLN_TEST_INVALID(mln_test_submit_settings(map, invalid[i], NULL));
  }
  // A rejected command publishes nothing, so the snapshot keeps the defaults.
  MLN_TEST_OK(mln_test_map_fence(map));
  const mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_VIEW_NORTH_UP, snapshot.view.viewport.north_orientation
  );
  TEST_ASSERT_EQUAL_DOUBLE(2.5, snapshot.tile.lod_zoom_tolerance);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A limit that the map rejects when the command applies fails the whole
// command, so the settings beside it keep their values.
static void a_rejected_limit_leaves_the_other_settings_as_they_were(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_RPC_OK(mln_rpc_set_map_settings(
    &rpc.client, map, (mln_msg_map_settings){.min_zoom = {true, 5}},
    rpc.mailbox, 1, NULL
  ));
  const mln_view_map_snapshot before = read_snapshot(map);

  // The maximum zoom alone is valid, so only the map sees that it falls below
  // the minimum zoom.
  const mln_msg_map_settings rejected = {
    .max_zoom = {true, 3},
    .north_orientation = {true, MLN_VIEW_NORTH_RIGHT},
    .lod_zoom_tolerance = {true, 0},
    .enable_placement_transitions = {true, false}
  };
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "minimum zoom",
    mln_rpc_set_map_settings(&rpc.client, map, rejected, rpc.mailbox, 1, NULL)
  );
  MLN_TEST_OK(mln_test_map_fence(map));
  const mln_view_map_snapshot after = read_snapshot(map);
  TEST_ASSERT_EQUAL_DOUBLE(
    before.camera_settings.max_zoom, after.camera_settings.max_zoom
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_VIEW_NORTH_UP, after.view.viewport.north_orientation
  );
  TEST_ASSERT_EQUAL_DOUBLE(2.5, after.tile.lod_zoom_tolerance);
  TEST_ASSERT_TRUE(after.transitions.enable_placement_transitions);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A command that sets the limits or what decides the lowest zoom checks the
// limits against the viewport it sets, not the one the map had; other viewport
// settings check nothing. Each map takes a maximum zoom of 1 at 256 pixels
// tall, then grows to 1536 pixels, where the world's height shows at zoom
// log2(1536 / 512), so the height constraint rules that maximum out.
static void limits_are_checked_against_the_viewport_their_command_sets(void) {
  static const struct {
    const char* label;
    mln_msg_constrain_mode initial_mode;
    bool offset_only;
    mln_msg_constrain_mode requested_mode;
    mln_status expected;
    mln_msg_constrain_mode expected_mode;
  } rows[] = {
    {"lifting the constraint", MLN_CONSTRAIN_MODE_HEIGHT_ONLY, false,
     MLN_CONSTRAIN_MODE_NONE, MLN_STATUS_OK, MLN_CONSTRAIN_MODE_NONE},
    {"imposing the constraint", MLN_CONSTRAIN_MODE_NONE, false,
     MLN_CONSTRAIN_MODE_HEIGHT_ONLY, MLN_STATUS_INVALID_ARGUMENT,
     MLN_CONSTRAIN_MODE_NONE},
    {"a frustum offset under limits the resize outgrew",
     MLN_CONSTRAIN_MODE_HEIGHT_ONLY, true, MLN_CONSTRAIN_MODE_NONE,
     MLN_STATUS_OK, MLN_CONSTRAIN_MODE_HEIGHT_ONLY},
  };
  mln_runtime runtime = mln_test_create_runtime();
  for (size_t index = 0; index < sizeof(rows) / sizeof(rows[0]); index += 1) {
    const char* label = rows[index].label;
    mln_msg_create_map create = mln_test_map_options();
    create.initial_extent.height = 256;
    mln_map map = mln_test_create_map_with_options(runtime, &create);
    const mln_msg_map_settings initial = {
      .constrain_mode = {true, rows[index].initial_mode}, .max_zoom = {true, 1}
    };
    MLN_TEST_RPC_OK(
      mln_rpc_set_map_settings(&rpc.client, map, initial, rpc.mailbox, 1, NULL)
    );
    MLN_TEST_RPC_OK(mln_test_resize(
      map,
      (mln_msg_logical_extent){
        .width = create.initial_extent.width,
        .height = 1536,
        .scale_factor = 1.0
      },
      &rpc
    ));

    const bool offset_applied = rows[index].offset_only;
    const mln_msg_map_settings settings = {
      .constrain_mode = {!offset_applied, rows[index].requested_mode},
      .frustum_offset = {offset_applied, {.top = 8}},
      .max_zoom = {!offset_applied, 1}
    };
    MLN_TEST_RPC_EXPECT(
      rows[index].expected, "",
      mln_rpc_set_map_settings(&rpc.client, map, settings, rpc.mailbox, 1, NULL)
    );
    MLN_TEST_OK_MESSAGE(mln_test_map_fence(map), label);
    const mln_view_map_snapshot after = read_snapshot(map);
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(
      1.0, after.camera_settings.max_zoom, label
    );
    TEST_ASSERT_EQUAL_UINT32_MESSAGE(
      rows[index].expected_mode, after.camera_settings.constrain_mode, label
    );
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(
      offset_applied ? 8.0 : 0.0, after.view.viewport.frustum_offset.top, label
    );
    mln_test_destroy_map(map);
  }
  mln_test_destroy_runtime(runtime);
}

static mln_msg_wire_screen_point pixel_of(
  mln_map map, mln_msg_wire_lat_lng coordinate
) {
  mln_msg_projected_point projected = {0};
  MLN_TEST_OK(mln_test_project(
    map,
    (mln_msg_project_coordinates){
      .coordinates =
        {&(mln_msg_wire_lat_lng){coordinate.latitude, coordinate.longitude}, 1}
    },
    &projected, NULL
  ));
  return projected.point;
}

// Sets the padding, and the keep mode when `keep` isn't null.
static void set_padding_keeping(
  mln_map map, mln_msg_edge_insets padding, const mln_msg_padding_keep* keep
) {
  mln_msg_map_settings options = {0};
  options.padding.present = true;
  options.padding.value = padding;
  if (keep) {
    options.padding_keep.present = true;
    options.padding_keep.value = *keep;
  }
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
}

// A change of the padding without a keep mode keeps the center's location,
// which then draws at the new focal point. Keeping the picture instead leaves
// every location where it drew, and the one at the new focal point becomes
// the center.
static void a_padding_change_keeps_the_center_or_the_picture(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_msg_camera_update update = {0};
  update.camera.center.present = true;
  update.camera.zoom.present = true;
  update.camera.center.value =
    (mln_msg_wire_lat_lng){.latitude = 37.0, .longitude = -122.0};
  update.camera.zoom.value = 10.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  const mln_msg_wire_lat_lng center = {
    update.camera.center.value.latitude, update.camera.center.value.longitude
  };

  // The map is 64 pixels square, so a sheet over its lower half moves the
  // focal point to (32, 16).
  const mln_msg_edge_insets sheet = {.bottom = 32.0};
  set_padding_keeping(map, sheet, NULL);
  mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_MEMORY(
    &sheet, &snapshot.view.viewport.padding, sizeof(sheet)
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, center.latitude, snapshot.view.camera.center.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, center.longitude, snapshot.view.camera.center.longitude
  );
  mln_msg_wire_screen_point drawn = pixel_of(map, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 32.0, drawn.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 16.0, drawn.y);

  const mln_msg_padding_keep picture = MLN_PADDING_KEEP_PICTURE;
  set_padding_keeping(map, (mln_msg_edge_insets){0}, &picture);
  snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, snapshot.view.viewport.padding.bottom);
  drawn = pixel_of(map, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 32.0, drawn.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 16.0, drawn.y);
  TEST_ASSERT_LESS_THAN_DOUBLE(
    center.latitude, snapshot.view.camera.center.latitude
  );
  const mln_msg_wire_screen_point new_center =
    pixel_of(map, snapshot.view.camera.center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 32.0, new_center.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 32.0, new_center.y);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void map_extent_snapshot_tracks_resize_and_scale_factor(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.width = 512;
  options.initial_extent.scale_factor = 1.1;
  mln_map map = mln_test_create_map_with_options(runtime, &options);

  mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_UINT32(512, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(256, snapshot.view.extent.height);
  TEST_ASSERT_EQUAL_DOUBLE(1.1, snapshot.view.extent.scale_factor);
  const uint64_t initial_generation = snapshot.generation;

  MLN_TEST_RPC_OK(mln_test_resize(
    map,
    (mln_msg_logical_extent){.width = 96, .height = 48, .scale_factor = 2.0},
    &rpc
  ));
  MLN_TEST_OK(mln_test_map_fence(map));
  snapshot = read_snapshot(map);
  TEST_ASSERT_GREATER_THAN_UINT64(initial_generation, snapshot.generation);
  TEST_ASSERT_EQUAL_UINT32(96, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(48, snapshot.view.extent.height);
  TEST_ASSERT_EQUAL_DOUBLE(2.0, snapshot.view.extent.scale_factor);

  const uint64_t render_update = snapshot.latest_render_update_generation;
  MLN_TEST_RPC_OK(mln_test_resize(
    map,
    (mln_msg_logical_extent){.width = 96, .height = 48, .scale_factor = 2.0},
    &rpc
  ));
  MLN_TEST_OK(mln_test_map_fence(map));
  snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_UINT64(
    render_update, snapshot.latest_render_update_generation
  );

  // A rejected resize leaves the size and the scale factor as they were.
  const mln_msg_logical_extent invalid[] = {
    {.width = 0, .height = 48, .scale_factor = 2.0},
    {.width = 96, .height = 48, .scale_factor = 0.0},
    {.width = 96, .height = 48, .scale_factor = -1.0},
    {.width = 96, .height = 48, .scale_factor = NAN},
    {.width = 96, .height = 48, .scale_factor = INFINITY},
  };
  for (size_t index = 0; index < sizeof(invalid) / sizeof(invalid[0]);
       index += 1) {
    MLN_TEST_INVALID(mln_test_resize(map, invalid[index], NULL));
  }
  MLN_TEST_OK(mln_test_map_fence(map));
  snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_UINT32(96, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_DOUBLE(2.0, snapshot.view.extent.scale_factor);

  MLN_TEST_INVALID(mln_test_snapshot(MLN_HANDLE_NULL, &snapshot, NULL));
  MLN_TEST_INVALID(mln_test_snapshot(map, NULL, NULL));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The transition settings are the map's, so a style that loads keeps them.
static void transition_settings_read_back_and_outlast_a_style_load(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_TRUE(snapshot.transitions.enable_placement_transitions);
  TEST_ASSERT_EQUAL_DOUBLE(0.65, snapshot.transitions.easing.x1);
  TEST_ASSERT_EQUAL_DOUBLE(0.35, snapshot.transitions.easing.x2);

  const mln_msg_map_settings transitions = {
    .transition_easing = {true, {.x1 = 0.0, .y1 = 0.0, .x2 = 0.25, .y2 = 1.0}},
    .enable_placement_transitions = {true, false},
  };
  MLN_TEST_RPC_OK(mln_rpc_set_map_settings(
    &rpc.client, map, transitions, rpc.mailbox, 1, NULL
  ));
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  snapshot = read_snapshot(map);
  TEST_ASSERT_FALSE(snapshot.transitions.enable_placement_transitions);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, snapshot.transitions.easing.x1);
  TEST_ASSERT_EQUAL_DOUBLE(0.25, snapshot.transitions.easing.x2);
  TEST_ASSERT_EQUAL_DOUBLE(1.0, snapshot.transitions.easing.y2);

  // Settings that the options don't set keep their values.
  const mln_msg_map_settings placement = {
    .enable_placement_transitions = {true, true},
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, placement, rpc.mailbox, 1, NULL)
  );
  snapshot = read_snapshot(map);
  TEST_ASSERT_TRUE(snapshot.transitions.enable_placement_transitions);
  TEST_ASSERT_EQUAL_DOUBLE(0.25, snapshot.transitions.easing.x2);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The clear color is the map's, defaults to transparent, and outlasts a style
// load and unrelated option changes.
static void clear_color_reads_back_and_outlasts_a_style_load(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_FLOAT(0.0f, snapshot.clear_color.r);
  TEST_ASSERT_EQUAL_FLOAT(0.0f, snapshot.clear_color.g);
  TEST_ASSERT_EQUAL_FLOAT(0.0f, snapshot.clear_color.b);
  TEST_ASSERT_EQUAL_FLOAT(0.0f, snapshot.clear_color.a);

  const mln_msg_map_settings clear = {
    .clear_color = {true, {.r = 0.25f, .g = 0.5f, .b = 0.75f, .a = 1.0f}},
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, clear, rpc.mailbox, 1, NULL)
  );
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_FLOAT(0.25f, snapshot.clear_color.r);
  TEST_ASSERT_EQUAL_FLOAT(0.5f, snapshot.clear_color.g);
  TEST_ASSERT_EQUAL_FLOAT(0.75f, snapshot.clear_color.b);
  TEST_ASSERT_EQUAL_FLOAT(1.0f, snapshot.clear_color.a);

  // Unrelated option changes keep the clear color.
  const mln_msg_map_settings unrelated = {
    .enable_placement_transitions = {true, false},
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, unrelated, rpc.mailbox, 1, NULL)
  );
  snapshot = read_snapshot(map);
  TEST_ASSERT_EQUAL_FLOAT(0.25f, snapshot.clear_color.r);
  TEST_ASSERT_EQUAL_FLOAT(0.5f, snapshot.clear_color.g);
  TEST_ASSERT_EQUAL_FLOAT(0.75f, snapshot.clear_color.b);
  TEST_ASSERT_EQUAL_FLOAT(1.0f, snapshot.clear_color.a);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void antialiasing_sample_count_reads_back_from_create_and_set_options(
  void
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map default_map = mln_test_create_map(runtime);
  TEST_ASSERT_EQUAL_UINT32(
    1u, read_snapshot(default_map).antialiasing_sample_count
  );
  mln_test_destroy_map(default_map);

  const mln_msg_create_map create = {
    .initial_extent = {.width = 64, .height = 64, .scale_factor = 1.0},
    .map_mode = MLN_WIRE_MAP_MODE_STATIC,
    .antialiasing_sample_count = {true, 4u},
  };
  mln_map map = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_test_map_create_status(runtime, &create, &map));
  TEST_ASSERT_EQUAL_UINT32(4u, read_snapshot(map).antialiasing_sample_count);

  const mln_msg_map_settings disable = {
    .antialiasing_sample_count = {true, 0u},
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, disable, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_EQUAL_UINT32(1u, read_snapshot(map).antialiasing_sample_count);

  const mln_msg_map_settings enable = {
    .antialiasing_sample_count = {true, 4u},
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, enable, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_EQUAL_UINT32(4u, read_snapshot(map).antialiasing_sample_count);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void resizes_apply_in_order_and_the_last_sets_the_extent(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  mln_test_rpc first = mln_test_rpc_open();
  mln_test_rpc last = mln_test_rpc_open();
  MLN_TEST_OK(mln_test_resize(
    map,
    (mln_msg_logical_extent){.width = 96, .height = 48, .scale_factor = 1.0},
    &first
  ));
  MLN_TEST_OK(mln_test_resize(
    map,
    (mln_msg_logical_extent){.width = 64, .height = 32, .scale_factor = 1.0},
    &last
  ));

  mln_test_rpc_wait(&first);
  MLN_TEST_OK(first.reply.status);
  const uint64_t earlier = first.reply.generation;
  mln_test_rpc_close(&first);

  mln_test_rpc_wait(&last);
  MLN_TEST_OK(last.reply.status);
  const uint64_t committed = last.reply.generation;
  mln_test_rpc_close(&last);
  TEST_ASSERT_GREATER_THAN_UINT64(earlier, committed);

  const mln_view_map_snapshot snapshot = read_snapshot(map);
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64(committed, snapshot.generation);
  TEST_ASSERT_EQUAL_UINT32(64, snapshot.view.extent.width);
  TEST_ASSERT_EQUAL_UINT32(32, snapshot.view.extent.height);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

enum { submitting_threads = 4, commands_per_thread = 16 };

// What one submitting thread observed. The thread records rather than asserts,
// because an assertion must not unwind a thread the test did not start it on.
typedef struct submitter {
  mln_rpc_client client;
  uint64_t mailbox;
  atomic_bool ready;
  mln_map map;
  mln_status statuses[commands_per_thread];
  uint64_t generations[commands_per_thread];
  uint64_t snapshot_generations[commands_per_thread];
} submitter;

static void wake_submitter(void* context) {
  mln_test_flag_set(&((submitter*)context)->ready);
}

static void submit_commands(void* argument) {
  submitter* state = argument;
  for (size_t index = 0; index < commands_per_thread; index += 1) {
    mln_status status = mln_rpc_cancel_camera_transitions(
      &state->client, state->map, (mln_msg_option_u64){0}, state->mailbox, 1,
      NULL
    );
    if (status == MLN_STATUS_OK) {
      if (!mln_test_wait_for_flag(&state->ready)) return;
      atomic_store(&state->ready, false);
      mln_reply* batch = &state->client.reply;
      status = mln_mailbox_drain(state->mailbox, batch, NULL);
      if (status == MLN_STATUS_OK) {
        mln_wire_reader reader = {batch->message.data, batch->message.length};
        uint64_t count;
        mln_msg_envelope reply;
        if (
          !mln_wire_read_u64(&reader, &count) || count != 1 ||
          !mln_wire_read_envelope(&reader, &reply) || reader.length
        )
          return;
        state->generations[index] = reply.generation;
        status = reply.status;
      }
    }
    state->statuses[index] = status;
    mln_view_map_snapshot snapshot = {0};
    if (
      mln_rpc_map_snapshot(&state->client, state->map, &snapshot, NULL) ==
      MLN_STATUS_OK
    ) {
      state->snapshot_generations[index] = snapshot.generation;
    }
  }
}

static int compare_generations(const void* left, const void* right) {
  const uint64_t a = *(const uint64_t*)left;
  const uint64_t b = *(const uint64_t*)right;
  return (a > b) - (a < b);
}

static void generations_increase_across_submitting_threads(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  static submitter submitters[submitting_threads];
  mln_test_thread* threads[submitting_threads] = {0};
  for (size_t thread = 0; thread < submitting_threads; thread += 1) {
    submitters[thread] = (submitter){.map = map};
    const mln_wake wake = {
      .callback = wake_submitter, .user_data = &submitters[thread]
    };
    MLN_TEST_OK(mln_mailbox_create(&wake, &submitters[thread].mailbox, NULL));
    threads[thread] =
      mln_test_thread_start(submit_commands, &submitters[thread]);
  }
  for (size_t thread = 0; thread < submitting_threads; thread += 1) {
    mln_test_thread_join(threads[thread]);
    mln_rpc_close(&submitters[thread].client);
    MLN_TEST_OK(mln_handle_dispose(submitters[thread].mailbox, NULL));
  }

  uint64_t all[submitting_threads * commands_per_thread];
  size_t count = 0;
  for (size_t thread = 0; thread < submitting_threads; thread += 1) {
    const submitter* state = &submitters[thread];
    for (size_t index = 0; index < commands_per_thread; index += 1) {
      MLN_TEST_OK(state->statuses[index]);
      TEST_ASSERT_GREATER_OR_EQUAL_UINT64(
        state->generations[index], state->snapshot_generations[index]
      );
      if (index > 0) {
        TEST_ASSERT_GREATER_THAN_UINT64(
          state->generations[index - 1], state->generations[index]
        );
      }
      all[count] = state->generations[index];
      count += 1;
    }
  }
  qsort(all, count, sizeof(*all), compare_generations);
  for (size_t index = 1; index < count; index += 1) {
    TEST_ASSERT_GREATER_THAN_UINT64(all[index - 1], all[index]);
  }
  TEST_ASSERT_GREATER_OR_EQUAL_UINT64(
    all[count - 1], read_snapshot(map).generation
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(every_option_command_round_trips_through_the_snapshot);
  RUN_TEST(invalid_settings_leave_the_map_unchanged);
  RUN_TEST(a_rejected_limit_leaves_the_other_settings_as_they_were);
  RUN_TEST(limits_are_checked_against_the_viewport_their_command_sets);
  RUN_TEST(a_padding_change_keeps_the_center_or_the_picture);
  RUN_TEST(map_extent_snapshot_tracks_resize_and_scale_factor);
  RUN_TEST(transition_settings_read_back_and_outlast_a_style_load);
  RUN_TEST(clear_color_reads_back_and_outlasts_a_style_load);
  RUN_TEST(antialiasing_sample_count_reads_back_from_create_and_set_options);
  RUN_TEST(resizes_apply_in_order_and_the_last_sets_the_extent);
  RUN_TEST(generations_increase_across_submitting_threads);
}
