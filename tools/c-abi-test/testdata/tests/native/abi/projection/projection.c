// Map view conversions and their coordinate, location info, and world-point
// queries, in the map's current view or in an explicit view.

#include <math.h>
#include <string.h>

#include "support/test_support.h"
#include "support/view.h"

static mln_msg_wire_screen_point projected_pixel(
  mln_map map, const mln_msg_map_view* view, mln_msg_wire_lat_lng coordinate
) {
  mln_msg_projected_point projected = {0};
  MLN_TEST_OK(mln_test_project(
    map,
    (mln_msg_project_coordinates){
      .view = mln_test_saved_view(view), .coordinates = {&coordinate, 1}
    },
    &projected, NULL
  ));
  return projected.point;
}

// Null view converts for the map's current view, agreeing with its snapshot's
// view. Without terrain it has no ground to read, and a released map rejects
// further conversions.
static void null_view_converts_for_the_maps_view(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_msg_camera_update pitched = {0};
  pitched.mode = MLN_CAMERA_MODE_JUMP;
  pitched.camera.zoom.present = true;
  pitched.camera.pitch.present = true;
  pitched.camera.zoom.value = 4.0;
  pitched.camera.pitch.value = 50.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, pitched, rpc.mailbox, 1, NULL)
  );

  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));

  const mln_msg_wire_lat_lng coordinates[] = {
    {.latitude = 0.0, .longitude = 0.0},
    {.latitude = 10.0, .longitude = 20.0},
    {.latitude = -5.0, .longitude = -8.0},
  };
  for (size_t index = 0; index < 3; index += 1) {
    const mln_msg_wire_screen_point expected =
      projected_pixel(map, &snapshot.view, coordinates[index]);
    const mln_msg_wire_screen_point actual =
      projected_pixel(map, NULL, coordinates[index]);
    TEST_ASSERT_DOUBLE_WITHIN(1e-9, expected.x, actual.x);
    TEST_ASSERT_DOUBLE_WITHIN(1e-9, expected.y, actual.y);
  }

  const mln_msg_wire_lat_lng origin = {.latitude = 0.0, .longitude = 0.0};
  mln_msg_location_info info = {0};
  MLN_TEST_OK(mln_test_location(
    map,
    (mln_msg_location_query){
      .coordinate = {true, origin}, .terrain_elevation = true
    },
    &info, NULL
  ));
  TEST_ASSERT_FALSE(info.elevation_meters.present);
  mln_test_destroy_map(map);
  mln_msg_projected_point point = {0};
  MLN_TEST_INVALID_STATE(mln_test_project(
    map, (mln_msg_project_coordinates){.coordinates = {&origin, 1}}, &point,
    NULL
  ));
  MLN_TEST_INVALID_STATE(mln_test_project(
    map,
    (mln_msg_project_coordinates){
      .view = mln_test_saved_view(&snapshot.view), .coordinates = {&origin, 1}
    },
    &point, NULL
  ));
  MLN_TEST_INVALID_STATE(mln_test_location(
    map,
    (mln_msg_location_query){
      .coordinate = {true, origin}, .terrain_elevation = true
    },
    &info, NULL
  ));
  mln_test_destroy_runtime(runtime);
}

static void conversions_follow_committed_extent_viewport_and_camera_projection(
  void
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot initial = {0};
  mln_rpc_client saved = {0};
  MLN_TEST_OK(mln_rpc_map_snapshot(&saved, map, &initial, NULL));

  MLN_TEST_RPC_OK(
    mln_test_resize(map, (mln_msg_logical_extent){512, 256, 1.0}, &rpc)
  );
  mln_msg_map_settings viewport = {0};
  viewport.padding.present = true;
  viewport.north_orientation.present = true;
  viewport.camera_projection.present = true;
  viewport.padding.value = (mln_msg_edge_insets){.top = 40.0, .left = 100.0};
  viewport.north_orientation.value = MLN_VIEW_NORTH_RIGHT;
  viewport.camera_projection.value = (mln_msg_camera_projection){
    .kind = MLN_CAMERA_PROJECTION_OBLIQUE,
    .data.oblique_value = {.x = 0.0, .y = -1.0},
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, viewport, rpc.mailbox, 1, NULL)
  );

  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_PROJECTION_OBLIQUE, snapshot.view.viewport.camera_projection.kind
  );
  TEST_ASSERT_EQUAL_MEMORY(
    &viewport.padding.value, &snapshot.view.viewport.padding,
    sizeof(viewport.padding.value)
  );

  const mln_msg_wire_lat_lng center = {
    snapshot.view.camera.center.latitude, snapshot.view.camera.center.longitude
  };
  // The center draws at the focal point, the middle of the visible area, at
  // (306, 148), in oblique mode as in perspective.
  const mln_msg_wire_screen_point centered =
    projected_pixel(map, &snapshot.view, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 306.0, centered.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 148.0, centered.y);
  // With a raised center altitude at 0 pitch, perspective keeps sea level at
  // the focal point while oblique (height_offset (0, -1)) shifts sea level
  // downward.
  mln_msg_map_view raised = snapshot.view;
  raised.camera.center_altitude = 1000000.0;
  const mln_msg_wire_screen_point oblique_raised =
    projected_pixel(map, &raised, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, centered.x, oblique_raised.x);
  TEST_ASSERT_GREATER_THAN_DOUBLE(centered.y + 1.0, oblique_raised.y);
  raised.viewport.camera_projection = (mln_msg_camera_projection){
    .kind = MLN_CAMERA_PROJECTION_PERSPECTIVE,
  };
  const mln_msg_wire_screen_point perspective_raised =
    projected_pixel(map, &raised, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, centered.x, perspective_raised.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, centered.y, perspective_raised.y);
  // North points right, so a coordinate north of the center lies to its right.
  const mln_msg_wire_screen_point northward = projected_pixel(
    map, &snapshot.view,
    (mln_msg_wire_lat_lng){
      .latitude = center.latitude + 10.0, .longitude = center.longitude
    }
  );
  TEST_ASSERT_GREATER_THAN_DOUBLE(centered.x + 1.0, northward.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, centered.y, northward.y);

  // Passing the earlier snapshot view keeps its earlier extent and viewport.
  const mln_msg_wire_screen_point earlier = projected_pixel(
    map, &initial.view,
    (mln_msg_wire_lat_lng){
      initial.view.camera.center.latitude, initial.view.camera.center.longitude
    }
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, initial.view.extent.width / 2.0, earlier.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, initial.view.extent.height / 2.0, earlier.y);
  mln_rpc_close(&saved);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct view_call {
  mln_map map;
  mln_msg_map_view view;
  bool null_view;
} view_call;

static void null_map(void* call) { ((view_call*)call)->map = MLN_HANDLE_NULL; }
static void null_view(void* call) { ((view_call*)call)->null_view = true; }
static void latitude_past_the_pole(void* call) {
  ((view_call*)call)->view.camera.center.latitude = 90.5;
}
static void negative_padding(void* call) {
  ((view_call*)call)->view.viewport.padding.left = -1.0;
}
static void focus_past_the_edge(void* call) {
  ((view_call*)call)->view.camera.focus.x = 1.5;
}
static void nan_bearing(void* call) {
  ((view_call*)call)->view.camera.bearing = NAN;
}
static void zoom_past_the_limit(void* call) {
  ((view_call*)call)->view.camera.zoom = 26.0;
}
static void zero_width(void* call) {
  ((view_call*)call)->view.extent.width = 0;
}
static void zero_scale_factor(void* call) {
  ((view_call*)call)->view.extent.scale_factor = 0.0;
}
static void infinite_oblique_offset(void* call) {
  ((view_call*)call)->view.viewport.camera_projection =
    (mln_msg_camera_projection){
      .kind = MLN_CAMERA_PROJECTION_OBLIQUE,
      .data.oblique_value = {.x = INFINITY, .y = 0.0},
  };
}
static void unknown_camera_projection(void* call) {
  ((view_call*)call)->view.viewport.camera_projection.kind = 9;
}
static void negative_frustum_offset(void* call) {
  ((view_call*)call)->view.viewport.frustum_offset.top = -1.0;
}
static void unknown_orientation(void* call) {
  ((view_call*)call)->view.viewport.north_orientation = 9;
}
static void unknown_projection_name(void* call) {
  ((view_call*)call)->view.projection.to =
    MLN_BUFFER_LITERAL("test:unregistered");
}
static void nan_projection_transition(void* call) {
  view_call* conv = call;
  conv->view.projection.to = MLN_BUFFER_LITERAL("vertical-perspective");
  conv->view.projection.transition = NAN;
}
static void halfway_to_the_globe(void* call) {
  view_call* conv = call;
  conv->view.projection.to = MLN_BUFFER_LITERAL("vertical-perspective");
  conv->view.projection.transition = 0.5;
}
static void globe_projection(void* call) {
  view_call* conv = call;
  conv->view.projection.from = MLN_BUFFER_LITERAL("globe");
  conv->view.projection.to = MLN_BUFFER_LITERAL("globe");
}
static void done_leaving_the_globe(void* call) {
  view_call* conv = call;
  conv->view.projection.from = MLN_BUFFER_LITERAL("globe");
  conv->view.projection.transition = 1.0;
}
static void zeroed_projection(void* call) {
  view_call* conv = call;
  conv->view.projection = (mln_msg_projection_definition){0};
}

static mln_status submit_view(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  (void)context;
  const view_call* call = descriptor;
  const mln_msg_wire_lat_lng origin = {0.0, 0.0};
  mln_msg_projected_point projected = {.point = {-1.0, -2.0}};
  const mln_status status = mln_test_project(
    call->map,
    (mln_msg_project_coordinates){
      .view = mln_test_saved_view(call->null_view ? NULL : &call->view),
      .coordinates = {&origin, 1}
    },
    &projected, diagnostic
  );
  if (status != MLN_STATUS_OK) {
    TEST_ASSERT_EQUAL_DOUBLE(-1.0, projected.point.x);
    TEST_ASSERT_EQUAL_DOUBLE(-2.0, projected.point.y);
  }
  return status;
}

static void conversions_reject_invalid_views(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  const view_call defaults = {.map = map, .view = snapshot.view};

  static const mln_test_validation_case cases[] = {
    {"a snapshot's view", NULL, MLN_STATUS_OK, NULL},
    {"the map's view", null_view, MLN_STATUS_OK, NULL},
    {"null map", null_map, MLN_STATUS_INVALID_ARGUMENT, "null receiver"},
    {"latitude past the pole", latitude_past_the_pole,
     MLN_STATUS_INVALID_ARGUMENT, "within [-90, 90]"},
    {"negative padding", negative_padding, MLN_STATUS_INVALID_ARGUMENT,
     "padding"},
    {"focus past the edge", focus_past_the_edge, MLN_STATUS_INVALID_ARGUMENT,
     "focus must be within 0 and 1"},
    {"non-finite bearing", nan_bearing, MLN_STATUS_INVALID_ARGUMENT, "finite"},
    {"zoom past the limit", zoom_past_the_limit, MLN_STATUS_INVALID_ARGUMENT,
     "limits"},
    {"zero width", zero_width, MLN_STATUS_INVALID_ARGUMENT, "extent"},
    {"zero scale factor", zero_scale_factor, MLN_STATUS_INVALID_ARGUMENT,
     "extent"},
    {"infinite oblique offset", infinite_oblique_offset,
     MLN_STATUS_INVALID_ARGUMENT, "height_offset"},
    {"unknown camera projection", unknown_camera_projection,
     MLN_STATUS_INVALID_ARGUMENT, NULL},
    {"negative frustum offset", negative_frustum_offset,
     MLN_STATUS_INVALID_ARGUMENT, "frustum offset"},
    {"unknown orientation", unknown_orientation, MLN_STATUS_INVALID_ARGUMENT,
     NULL},
    {"unknown projection name", unknown_projection_name,
     MLN_STATUS_INVALID_ARGUMENT, "isn't registered"},
    {"non-finite projection transition", nan_projection_transition,
     MLN_STATUS_INVALID_ARGUMENT, "projection transition"},
    {"done leaving the globe", done_leaving_the_globe, MLN_STATUS_OK, NULL},
    {"zeroed projection", zeroed_projection, MLN_STATUS_OK, NULL},
  };
  mln_test_run_validation_table(
    cases, sizeof(cases) / sizeof(cases[0]), &defaults, sizeof(defaults),
    submit_view, NULL
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A view whose style projection draws a globe, alone or halfway from
// Mercator, projects. Centered on the null island, it shows the center and
// hides the antipode.
static void a_globe_view_hides_the_far_side(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));

  static const struct {
    const char* label;
    void (*mutate)(void* call);
  } views[] = {
    {"halfway to the globe", halfway_to_the_globe},
    {"globe projection", globe_projection},
  };
  for (size_t index = 0; index < sizeof(views) / sizeof(views[0]); index += 1) {
    view_call call = {.view = snapshot.view};
    call.view.camera.center = (mln_msg_wire_lat_lng){0.0, 0.0};
    views[index].mutate(&call);
    const mln_msg_wire_lat_lng near_side = {0.0, 0.0};
    const mln_msg_wire_lat_lng far_side = {0.0, 180.0};
    mln_msg_location_info info = {
      .occluded = {true, true},
    };
    MLN_TEST_OK_MESSAGE(
      mln_test_location(
        map,
        (mln_msg_location_query){
          .view = mln_test_saved_view(&call.view),
          .coordinate = {true, near_side},
          .occluded = true
        },
        &info, NULL
      ),
      views[index].label
    );
    TEST_ASSERT_TRUE(info.occluded.present);
    TEST_ASSERT_FALSE_MESSAGE(info.occluded.value, views[index].label);
    MLN_TEST_OK_MESSAGE(
      mln_test_location(
        map,
        (mln_msg_location_query){
          .view = mln_test_saved_view(&call.view),
          .coordinate = {true, far_side},
          .occluded = true
        },
        &info, NULL
      ),
      views[index].label
    );
    TEST_ASSERT_TRUE(info.occluded.present);
    TEST_ASSERT_TRUE_MESSAGE(info.occluded.value, views[index].label);

    const mln_msg_wire_lat_lng sides[] = {near_side, far_side};
    mln_msg_projected_point projected[2] = {0};
    MLN_TEST_OK_MESSAGE(
      mln_test_project(
        map,
        (mln_msg_project_coordinates){
          .view = mln_test_saved_view(&call.view), .coordinates = {sides, 2}
        },
        projected, NULL
      ),
      views[index].label
    );
    TEST_ASSERT_FALSE_MESSAGE(projected[0].occluded, views[index].label);
    TEST_ASSERT_TRUE_MESSAGE(projected[1].occluded, views[index].label);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A view pitched to look north has its center at a camera distance of 1 and
// the ground past it farther. A coordinate to the southwest is behind the
// camera, where its point is a mirror image, up and to the right of the
// center's.
static void a_pitched_view_tells_a_coordinate_behind_the_camera_apart(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));

  mln_msg_map_view pitched = snapshot.view;
  pitched.camera.center = (mln_msg_wire_lat_lng){38.0, -77.0};
  pitched.camera.zoom = 18.0;
  pitched.camera.pitch = 60.0;
  const mln_msg_wire_lat_lng coordinates[] = {
    {38.0, -77.0}, {38.0001, -77.0}, {37.9, -77.1}
  };
  mln_msg_projected_point projected[3] = {0};
  MLN_TEST_OK(mln_test_project(
    map,
    (mln_msg_project_coordinates){
      .view = mln_test_saved_view(&pitched), .coordinates = {coordinates, 3}
    },
    projected, NULL
  ));
  const mln_msg_projected_point center = projected[0];
  const mln_msg_projected_point ahead = projected[1];
  const mln_msg_projected_point behind = projected[2];
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 1.0, center.camera_distance);
  TEST_ASSERT_GREATER_THAN_DOUBLE(1.0, ahead.camera_distance);
  TEST_ASSERT_LESS_THAN_DOUBLE(center.point.y, ahead.point.y);
  TEST_ASSERT_LESS_THAN_DOUBLE(0.0, behind.camera_distance);
  TEST_ASSERT_GREATER_THAN_DOUBLE(center.point.x, behind.point.x);
  TEST_ASSERT_LESS_THAN_DOUBLE(center.point.y, behind.point.y);
  for (size_t index = 0; index < 3; index += 1) {
    TEST_ASSERT_FALSE(projected[index].occluded);
  }

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A Mercator view hides no location.
static void a_mercator_view_hides_no_location(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_FALSE(snapshot.globe_rendering);
  TEST_ASSERT_EQUAL_size_t(
    sizeof("mercator") - 1, snapshot.view.projection.from.size
  );
  TEST_ASSERT_EQUAL_MEMORY(
    "mercator", snapshot.view.projection.from.data,
    snapshot.view.projection.from.size
  );
  TEST_ASSERT_EQUAL_size_t(
    sizeof("mercator") - 1, snapshot.view.projection.to.size
  );
  TEST_ASSERT_EQUAL_MEMORY(
    "mercator", snapshot.view.projection.to.data,
    snapshot.view.projection.to.size
  );

  const mln_msg_wire_lat_lng locations[] = {
    {0.0, 0.0}, {0.0, 180.0}, {-80.0, 90.0}
  };
  for (size_t index = 0; index < sizeof(locations) / sizeof(locations[0]);
       index += 1) {
    mln_msg_location_info info = {
      .occluded = {true, true},
    };
    MLN_TEST_OK(mln_test_location(
      map,
      (mln_msg_location_query){
        .view = mln_test_saved_view(&snapshot.view),
        .coordinate = {true, locations[index]},
        .occluded = true
      },
      &info, NULL
    ));
    TEST_ASSERT_TRUE(info.occluded.present);
    TEST_ASSERT_FALSE(info.occluded.value);
  }

  const mln_msg_wire_lat_lng invalid_coord = {91.0, 0.0};
  const mln_msg_wire_lat_lng origin = {0.0, 0.0};
  mln_msg_location_info unchanged = {
    .occluded = {true, true},
  };
  MLN_TEST_INVALID(mln_test_location(
    map,
    (mln_msg_location_query){
      .view = mln_test_saved_view(&snapshot.view),
      .coordinate = {true, invalid_coord},
      .occluded = true
    },
    &unchanged, NULL
  ));
  TEST_ASSERT_TRUE(unchanged.occluded.value);
  MLN_TEST_INVALID(mln_test_location(
    map,
    (mln_msg_location_query){
      .view = mln_test_saved_view(&snapshot.view),
      .coordinate = {true, origin},
      .occluded = true
    },
    NULL, NULL
  ));
  MLN_TEST_INVALID(mln_test_location(
    MLN_HANDLE_NULL,
    (mln_msg_location_query){
      .view = mln_test_saved_view(&snapshot.view),
      .coordinate = {true, origin},
      .occluded = true
    },
    &unchanged, NULL
  ));
  TEST_ASSERT_TRUE(unchanged.occluded.value);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Explicit views ignore the map's camera limits, so a frame view from before a
// limit change still converts.
static void explicit_view_ignores_the_maps_constraints(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_msg_map_settings bounds = {0};
  bounds.max_zoom.present = true;
  bounds.max_pitch.present = true;
  bounds.max_zoom.value = 4.0;
  bounds.max_pitch.value = (mln_msg_pitch_limit){
    .kind = MLN_PITCH_LIMIT_FIXED,
    .data.fixed_value = 10.0,
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, bounds, rpc.mailbox, 1, NULL)
  );
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));

  mln_msg_map_view beyond = snapshot.view;
  beyond.camera.zoom = 24.0;
  beyond.camera.pitch = 70.0;
  mln_msg_location_info info = {0};
  MLN_TEST_OK(mln_test_location(
    map,
    (mln_msg_location_query){
      .view = mln_test_saved_view(&beyond), .meters_per_pixel = true
    },
    &info, NULL
  ));
  TEST_ASSERT_TRUE(info.meters_per_pixel.value > 0.0);
  TEST_ASSERT_TRUE(info.meters_per_pixel.value < 1.0);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static mln_msg_wire_lat_lng coordinate_for_pixel(
  mln_map map, mln_msg_wire_screen_point point, bool unwrapped
) {
  mln_msg_wire_lat_lng coordinate = {0};
  MLN_TEST_OK(mln_test_unproject(
    map,
    (mln_msg_unproject_pixels){.points = {&point, 1}, .wrapped = !unwrapped},
    &coordinate, NULL
  ));
  return coordinate;
}

// Converts a batch and checks that each element agrees with the single call.
static void coordinates_for_pixels(
  mln_map map, const mln_msg_wire_screen_point* points, size_t count,
  bool unwrapped, mln_msg_wire_lat_lng* out_coordinates
) {
  MLN_TEST_OK(mln_test_unproject(
    map,
    (mln_msg_unproject_pixels){
      .points = {points, count}, .wrapped = !unwrapped
    },
    out_coordinates, NULL
  ));
  for (size_t index = 0; index < count; ++index) {
    const mln_msg_wire_lat_lng single =
      coordinate_for_pixel(map, points[index], unwrapped);
    TEST_ASSERT_EQUAL_DOUBLE(single.latitude, out_coordinates[index].latitude);
    TEST_ASSERT_EQUAL_DOUBLE(
      single.longitude, out_coordinates[index].longitude
    );
  }
}

static void jump_to(mln_map map, double longitude, double zoom) {
  mln_msg_camera_update update = {0};
  update.camera.center.present = true;
  update.camera.zoom.present = true;
  update.camera.center.value.latitude = 0.0;
  update.camera.center.value.longitude = longitude;
  update.camera.zoom.value = zoom;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
}

static void unwrapped_conversion_preserves_world_copies(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.width = 1024;
  options.initial_extent.height = 512;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  jump_to(map, 179.0, 0.0);

  // At zoom 0 the world is 512 pixels wide, so the viewport shows two copies.
  const mln_msg_wire_screen_point points[] = {
    {.x = 0.0, .y = 256.0},
    {.x = 512.0, .y = 256.0},
    {.x = 1024.0, .y = 256.0},
  };
  mln_msg_wire_lat_lng wrapped[3] = {0};
  mln_msg_wire_lat_lng unwrapped[3] = {0};
  coordinates_for_pixels(map, points, 3, false, wrapped);
  coordinates_for_pixels(map, points, 3, true, unwrapped);
  for (size_t index = 0; index < 3; index++) {
    TEST_ASSERT_TRUE(wrapped[index].longitude >= -180.0);
    TEST_ASSERT_TRUE(wrapped[index].longitude <= 180.0);
  }
  TEST_ASSERT_DOUBLE_WITHIN(1e-10, 179.0, unwrapped[1].longitude);
  TEST_ASSERT_TRUE(unwrapped[2].longitude - unwrapped[0].longitude > 360.0);

  const mln_msg_wire_lat_lng wrapped_right =
    coordinate_for_pixel(map, points[2], false);
  TEST_ASSERT_TRUE(wrapped_right.longitude >= -180.0);
  TEST_ASSERT_TRUE(wrapped_right.longitude <= 180.0);
  const mln_msg_wire_lat_lng unwrapped_right =
    coordinate_for_pixel(map, points[2], true);
  TEST_ASSERT_EQUAL_DOUBLE(unwrapped[2].longitude, unwrapped_right.longitude);

  // The right edge sits a full world east of the left edge, so the wrapped
  // conversion folds it back across the antimeridian and the unwrapped one
  // keeps the visible copy.
  TEST_ASSERT_TRUE(unwrapped_right.longitude > 180.0);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, wrapped_right.latitude, unwrapped_right.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, wrapped_right.longitude, unwrapped_right.longitude - 360.0
  );

  // At zoom 2 the viewport spans less than a world but still crosses the
  // antimeridian, so its edges unwrap onto either side of 180.
  jump_to(map, 179.0, 2.0);
  const mln_msg_wire_screen_point edges[] = {points[0], points[2]};
  mln_msg_wire_lat_lng edges_wrapped[2] = {0};
  mln_msg_wire_lat_lng edges_unwrapped[2] = {0};
  coordinates_for_pixels(map, edges, 2, false, edges_wrapped);
  coordinates_for_pixels(map, edges, 2, true, edges_unwrapped);
  TEST_ASSERT_TRUE(edges_unwrapped[0].longitude < edges_unwrapped[1].longitude);
  TEST_ASSERT_TRUE(edges_unwrapped[0].longitude < 180.0);
  TEST_ASSERT_TRUE(edges_unwrapped[1].longitude > 180.0);
  TEST_ASSERT_TRUE(
    edges_unwrapped[1].longitude - edges_unwrapped[0].longitude < 360.0
  );
  TEST_ASSERT_TRUE(edges_wrapped[0].longitude > 0.0);
  TEST_ASSERT_TRUE(edges_wrapped[1].longitude < 0.0);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static double meters_per_pixel(
  mln_map map, const mln_msg_map_view* view, double latitude
) {
  const mln_msg_wire_lat_lng coordinate = {
    .latitude = latitude, .longitude = 0.0
  };
  mln_msg_location_info info = {0};
  MLN_TEST_OK(mln_test_location(
    map,
    (mln_msg_location_query){
      .view = mln_test_saved_view(view),
      .coordinate = {true, coordinate},
      .meters_per_pixel = true
    },
    &info, NULL
  ));
  TEST_ASSERT_TRUE(info.meters_per_pixel.present);
  return info.meters_per_pixel.value;
}

static void meters_per_pixel_follows_the_camera_and_explicit_views(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_msg_camera_update update = {0};
  update.camera.zoom.present = true;
  update.camera.zoom.value = 3.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  mln_view_map_snapshot at_zoom_3 = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &at_zoom_3, NULL));

  const double at_creation = meters_per_pixel(map, NULL, 45.0);
  TEST_ASSERT_EQUAL_DOUBLE(
    at_creation, meters_per_pixel(map, &at_zoom_3.view, 45.0)
  );
  TEST_ASSERT_GREATER_THAN_DOUBLE(
    at_creation, meters_per_pixel(map, NULL, 0.0)
  );

  update.camera.zoom.value = 4.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    at_creation * 1e-9, at_creation / 2.0, meters_per_pixel(map, NULL, 45.0)
  );
  TEST_ASSERT_EQUAL_DOUBLE(
    at_creation, meters_per_pixel(map, &at_zoom_3.view, 45.0)
  );

  mln_msg_location_info untouched = {
    .meters_per_pixel = {true, -1.0},
  };
  const mln_msg_wire_lat_lng invalid[] = {
    {.latitude = 90.5, .longitude = 0.0},
    {.latitude = NAN, .longitude = 0.0},
    {.latitude = 0.0, .longitude = NAN},
  };
  for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); i++) {
    MLN_TEST_INVALID(mln_test_location(
      map,
      (mln_msg_location_query){
        .coordinate = {true, invalid[i]}, .meters_per_pixel = true
      },
      &untouched, NULL
    ));
  }
  TEST_ASSERT_EQUAL_DOUBLE(-1.0, untouched.meters_per_pixel.value);
  const mln_msg_wire_lat_lng origin = {0};
  MLN_TEST_INVALID(mln_test_location(
    map,
    (mln_msg_location_query){
      .coordinate = {true, origin}, .meters_per_pixel = true
    },
    NULL, NULL
  ));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct view_thread_probe {
  mln_map map;
  mln_msg_map_view view;
  mln_status pixel_status;
  mln_status coordinate_status;
  double round_trip_latitude;
} view_thread_probe;

static void view_foreign_thread(void* argument) {
  view_thread_probe* probe = argument;
  mln_msg_projected_point projected = {0};
  probe->pixel_status = mln_test_project(
    probe->map,
    (mln_msg_project_coordinates){
      .view = mln_test_saved_view(&probe->view),
      .coordinates =
        {&(mln_msg_wire_lat_lng){.latitude = 15.0, .longitude = 25.0}, 1}
    },
    &projected, NULL
  );
  mln_msg_wire_lat_lng coordinate = {0};
  probe->coordinate_status = mln_test_unproject(
    probe->map,
    (mln_msg_unproject_pixels){
      .view = mln_test_saved_view(&probe->view),
      .points = {&projected.point, 1},
      .wrapped = true
    },
    &coordinate, NULL
  );
  probe->round_trip_latitude = coordinate.latitude;
}

static void map_conversions_are_callable_from_foreign_threads(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  snapshot.view.camera.center =
    (mln_msg_wire_lat_lng){.latitude = 15.0, .longitude = 25.0};
  snapshot.view.camera.zoom = 3.0;
  view_thread_probe probe = {
    .map = map,
    .view = snapshot.view,
    .pixel_status = MLN_STATUS_INVALID_STATE,
    .coordinate_status = MLN_STATUS_INVALID_STATE,
    .round_trip_latitude = 0.0,
  };
  mln_test_thread* thread = mln_test_thread_start(view_foreign_thread, &probe);
  mln_test_thread_join(thread);

  MLN_TEST_OK(probe.pixel_status);
  MLN_TEST_OK(probe.coordinate_status);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 15.0, probe.round_trip_latitude);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void conversions_reject_invalid_inputs_without_writing_outputs(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const mln_msg_wire_lat_lng coordinates[] = {
    {0.0, 0.0}, {10.0, 20.0}, {91.0, 0.0}
  };
  mln_msg_projected_point points[3] = {0};
  points[0].point = (mln_msg_wire_screen_point){-1.0, -2.0};
  points[1].point = (mln_msg_wire_screen_point){-3.0, -4.0};
  points[2].point = (mln_msg_wire_screen_point){-5.0, -6.0};
  mln_msg_projected_point points_before[3];
  memcpy(points_before, points, sizeof(points));
  MLN_TEST_INVALID(mln_test_project(
    map, (mln_msg_project_coordinates){.coordinates = {coordinates, 3}}, points,
    MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "latitude"));
  mln_rpc_client client = {0};
  const mln_msg_project_coordinates missing = {.coordinates = {NULL, 1}};
  mln_wire_sequence sequence;
  MLN_TEST_INVALID(
    mln_rpc_pixels_for_lat_lngs(&client, map, missing, &sequence, NULL)
  );
  MLN_TEST_INVALID(mln_rpc_pixels_for_lat_lngs(
    &client, map, (mln_msg_project_coordinates){0}, NULL, NULL
  ));
  mln_rpc_close(&client);
  MLN_TEST_INVALID(mln_test_project(
    MLN_HANDLE_NULL,
    (mln_msg_project_coordinates){.coordinates = {coordinates, 1}}, points, NULL
  ));
  TEST_ASSERT_EQUAL_MEMORY(points_before, points, sizeof(points));

  const mln_msg_wire_screen_point invalid[] = {
    {0.0, 0.0}, {20.0, 10.0}, {0.0, NAN}
  };
  mln_msg_wire_lat_lng outputs[] = {{-1.0, -2.0}, {-3.0, -4.0}, {-5.0, -6.0}};
  const mln_msg_wire_lat_lng outputs_before[3] = {
    {-1.0, -2.0}, {-3.0, -4.0}, {-5.0, -6.0}
  };
  for (size_t index = 0; index < 2; ++index) {
    const bool wrapped = index == 0;
    MLN_TEST_INVALID(mln_test_unproject(
      map,
      (mln_msg_unproject_pixels){.points = {invalid, 3}, .wrapped = wrapped},
      outputs, MLN_TEST_DIAGNOSTIC
    ));
    TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "finite"));
    MLN_TEST_INVALID(mln_test_unproject(
      MLN_HANDLE_NULL,
      (mln_msg_unproject_pixels){.points = {invalid, 1}, .wrapped = wrapped},
      outputs, NULL
    ));
  }
  TEST_ASSERT_EQUAL_MEMORY(outputs_before, outputs, sizeof(outputs));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void north_direction_and_bearing_for_heading_follow_camera(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_msg_camera_update update = {0};
  update.mode = MLN_CAMERA_MODE_JUMP;
  update.camera.bearing.present = true;
  update.camera.zoom.present = true;
  update.camera.zoom.value = 10.0;
  update.camera.bearing.value = 35.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );

  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(MLN_TRUE_NORTH_ANGLE, snapshot.north_direction.kind);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, -35.0, snapshot.north_direction.data.angle_value
  );

  mln_msg_location_info info = {0};
  MLN_TEST_OK(mln_test_location(map, (mln_msg_location_query){0}, &info, NULL));
  TEST_ASSERT_TRUE(info.is_geographic);
  TEST_ASSERT_FALSE(info.north_direction.present);

  MLN_TEST_OK(mln_test_location(
    map, (mln_msg_location_query){.north_direction = true}, &info, NULL
  ));
  TEST_ASSERT_TRUE(info.north_direction.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_TRUE_NORTH_ANGLE, info.north_direction.value.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, -35.0, info.north_direction.value.data.angle_value
  );

  const mln_msg_wire_lat_lng north_pole = {.latitude = 90.0, .longitude = 0.0};
  mln_msg_location_info at_pole = {0};
  MLN_TEST_OK(mln_test_location(
    map,
    (mln_msg_location_query){
      .coordinate = {true, north_pole}, .north_direction = true
    },
    &at_pole, NULL
  ));
  TEST_ASSERT_TRUE(at_pole.north_direction.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_TRUE_NORTH_NORTH_POLE, at_pole.north_direction.value.kind
  );

  mln_rpc_client client = {0};
  mln_msg_option_f64 heading;
  mln_msg_heading_query query = {0};
  MLN_TEST_OK(mln_rpc_bearing_for_heading(&client, map, query, &heading, NULL));
  TEST_ASSERT_TRUE(heading.present);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 0.0, heading.value);
  query.coordinate = (mln_msg_option_wire_lat_lng){true, {40.0, -74.0}};
  query.heading_degrees = 90.0;
  MLN_TEST_OK(mln_rpc_bearing_for_heading(&client, map, query, &heading, NULL));
  TEST_ASSERT_TRUE(heading.present);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 90.0, heading.value);
  query.coordinate.value = north_pole;
  MLN_TEST_OK(mln_rpc_bearing_for_heading(&client, map, query, &heading, NULL));
  TEST_ASSERT_FALSE(heading.present);
  query.heading_degrees = NAN;
  MLN_TEST_INVALID(
    mln_rpc_bearing_for_heading(&client, map, query, &heading, NULL)
  );
  mln_rpc_close(&client);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void world_points_round_trip_and_reject_invalid_inputs(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  const mln_msg_wire_lat_lng coords[] = {
    {.latitude = 0.0, .longitude = 0.0},
    {.latitude = 0.0, .longitude = 360.0},
  };
  mln_rpc_client client = {0};
  mln_wire_sequence result;
  const mln_msg_project_coordinates input = {.coordinates = {coords, 2}};
  MLN_TEST_OK(
    mln_rpc_world_points_for_lat_lngs(&client, map, input, &result, NULL)
  );
  TEST_ASSERT_EQUAL_size_t(2, result.count);
  mln_msg_world_point world[2];
  for (size_t i = 0; i < 2; i++) {
    TEST_ASSERT_TRUE(mln_wire_read_world_point(&result.items, &world[i]));
    TEST_ASSERT_DOUBLE_WITHIN(1e-12, 0.5 + (double)i, world[i].x);
    TEST_ASSERT_DOUBLE_WITHIN(1e-12, 0.5, world[i].y);
  }
  for (size_t i = 0; i < 2; i++) {
    const mln_msg_unproject_world query = {
      .points = {world, 2}, .wrapped = i == 0
    };
    MLN_TEST_OK(
      mln_rpc_lat_lngs_for_world_points(&client, map, query, &result, NULL)
    );
    TEST_ASSERT_EQUAL_size_t(2, result.count);
    mln_msg_wire_lat_lng back;
    TEST_ASSERT_TRUE(mln_wire_read_wire_lat_lng(&result.items, &back));
    TEST_ASSERT_TRUE(mln_wire_read_wire_lat_lng(&result.items, &back));
    TEST_ASSERT_DOUBLE_WITHIN(1e-12, i == 0 ? 0.0 : 360.0, back.longitude);
  }
  world[1].x = NAN;
  const mln_msg_unproject_world invalid = {
    .points = {world, 2}, .wrapped = true
  };
  MLN_TEST_INVALID(
    mln_rpc_lat_lngs_for_world_points(&client, map, invalid, &result, NULL)
  );
  mln_rpc_close(&client);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(conversions_reject_invalid_inputs_without_writing_outputs);
  RUN_TEST(conversions_follow_committed_extent_viewport_and_camera_projection);
  RUN_TEST(null_view_converts_for_the_maps_view);
  RUN_TEST(conversions_reject_invalid_views);
  RUN_TEST(a_globe_view_hides_the_far_side);
  RUN_TEST(a_pitched_view_tells_a_coordinate_behind_the_camera_apart);
  RUN_TEST(a_mercator_view_hides_no_location);
  RUN_TEST(explicit_view_ignores_the_maps_constraints);
  RUN_TEST(unwrapped_conversion_preserves_world_copies);
  RUN_TEST(meters_per_pixel_follows_the_camera_and_explicit_views);
  RUN_TEST(north_direction_and_bearing_for_heading_follow_camera);
  RUN_TEST(world_points_round_trip_and_reject_invalid_inputs);
  RUN_TEST(map_conversions_are_callable_from_foreign_threads);
}
