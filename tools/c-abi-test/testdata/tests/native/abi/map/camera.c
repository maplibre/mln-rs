// The map camera and its constraints.

#include <math.h>

#include "support/camera.h"

#include "support/test_support.h"
#include "support/view.h"

static mln_map create_square_map(mln_runtime runtime, uint32_t side) {
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent = (mln_msg_logical_extent){
    .width = side, .height = side, .scale_factor = 1.0
  };
  return mln_test_create_map_with_options(runtime, &options);
}

static void jump(mln_map map, mln_msg_camera_options camera) {
  const mln_msg_camera_update update = {.camera = camera};
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
}

static mln_msg_wire_lat_lng coordinate_at(
  mln_map map, mln_msg_wire_screen_point point
) {
  mln_msg_wire_lat_lng coordinate = {0};
  MLN_TEST_OK(mln_test_unproject(
    map,
    (mln_msg_unproject_pixels){
      .points = {&(mln_msg_wire_screen_point){point.x, point.y}, 1},
      .wrapped = true
    },
    &coordinate, NULL
  ));
  return (mln_msg_wire_lat_lng){coordinate.latitude, coordinate.longitude};
}

typedef struct camera_row {
  const char* label;
  mln_msg_camera_options camera;
} camera_row;

static const camera_row camera_rows[] = {
  {"center", {.center = {true, {-33.8688, 151.2093}}}},
  {"zoom", {.zoom = {true, 7.25}}},
  {"bearing", {.bearing = {true, -45.0}}},
  {"pitch", {.pitch = {true, 40.0}}},
  {"focus", {.focus = {true, {0.25, 0.75}}}},
  {"roll", {.roll = {true, 15.0}}},
  {"field of view", {.field_of_view = {true, 45.0}}},
};

static void assert_camera_field(
  const char* label, const mln_msg_camera_options* sent,
  const mln_msg_camera* got
) {
  if (sent->center.present) {
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, sent->center.value.latitude, got->center.latitude, label
    );
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, sent->center.value.longitude, got->center.longitude, label
    );
  }
  if (sent->zoom.present) {
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-9, sent->zoom.value, got->zoom, label);
  }
  if (sent->bearing.present) {
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, sent->bearing.value, got->bearing, label
    );
  }
  if (sent->pitch.present) {
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, sent->pitch.value, got->pitch, label
    );
  }
  if (sent->focus.present) {
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(sent->focus.value.x, got->focus.x, label);
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(sent->focus.value.y, got->focus.y, label);
  }
  if (sent->roll.present) {
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-9, sent->roll.value, got->roll, label);
  }
  if (sent->field_of_view.present) {
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, sent->field_of_view.value, got->field_of_view, label
    );
  }
}

static void set_fixed_limits(mln_map map) {
  mln_msg_map_settings limits = {0};
  limits.max_pitch.present = true;
  limits.bearing_limit.present = true;
  limits.max_pitch.value = (mln_msg_pitch_limit){
    .kind = MLN_PITCH_LIMIT_FIXED,
    .data.fixed_value = 60.0,
  };
  limits.bearing_limit.value = (mln_msg_bearing_limit){
    .kind = MLN_BEARING_LIMIT_FREE,
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, limits, rpc.mailbox, 1, NULL)
  );
}

static void every_camera_field_round_trips_through_the_snapshot(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  set_fixed_limits(map);

  for (size_t index = 0; index < sizeof(camera_rows) / sizeof(*camera_rows);
       index += 1) {
    const camera_row* row = &camera_rows[index];
    jump(map, row->camera);
    const mln_msg_camera_state queried = mln_test_camera_state(map);
    assert_camera_field(row->label, &row->camera, &queried.camera);

    mln_view_map_snapshot snapshot = {0};
    MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
    TEST_ASSERT_GREATER_OR_EQUAL_UINT64(
      queried.generation, snapshot.generation
    );
    const mln_msg_camera captured = snapshot.view.camera;
    assert_camera_field(row->label, &row->camera, &captured);

    for (size_t earlier = 0; earlier < index; earlier += 1) {
      assert_camera_field(
        camera_rows[earlier].label, &camera_rows[earlier].camera,
        &queried.camera
      );
    }
  }

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void queued_immediate_deltas_compose_exactly(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  jump(
    map, (mln_msg_camera_options){
           .center = {true, {37.7749, -122.4194}},
           .zoom = {true, 11.0},
           .bearing = {true, 12.0},
           .pitch = {true, 30.0},
           .focus = {true, {0.4, 0.6}},
           .anchor = {true, {25, 30}},
         }
  );
  const mln_msg_camera_delta steps[] = {
    {.offset = {true, {5, -3}}},
    {.scale = {true, 2}, .anchor = {true, {25, 30}}},
    {.pitch = {true, 5}},
  };
  for (size_t i = 0; i < sizeof(steps) / sizeof(*steps); ++i) {
    MLN_TEST_RPC_DISCARD(
      mln_rpc_apply_camera_delta(&client, map, steps[i], 0, 0, NULL)
    );
  }
  const mln_msg_camera_delta turn = {.bearing = {true, 10}};
  for (int i = 0; i < 4; ++i) {
    MLN_TEST_RPC_DISCARD(
      mln_rpc_apply_camera_delta(&client, map, turn, 0, 0, NULL)
    );
  }
  MLN_TEST_RPC_OK(
    mln_rpc_apply_camera_delta(&rpc.client, map, turn, rpc.mailbox, 1, NULL)
  );

  const mln_msg_camera_state result = mln_test_camera_state(map);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 12.0, result.camera.zoom);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 62.0, result.camera.bearing);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 35.0, result.camera.pitch);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct delta_row {
  const char* label;
  mln_msg_camera_delta delta;
} delta_row;

static const delta_row delta_rows[] = {
  {"pan up and left", {.offset = {true, {-32, -16}}}},
  {"scale out about an edge",
   {.scale = {true, 0.5}, .anchor = {true, {256, 128}}}},
  {"rotate clockwise", {.bearing = {true, 30}}},
  {"tilt away from straight down", {.pitch = {true, 20}}},
  {"tilt about a point", {.pitch = {true, 10}, .anchor = {true, {96, 200}}}},
  {"scale, rotate, and tilt about a point",
   {.scale = {true, 1.5},
    .bearing = {true, -15},
    .pitch = {true, -10},
    .anchor = {true, {180, 160}}}},
  {"pan, then scale and rotate about the center",
   {.offset = {true, {20, -12}}, .scale = {true, 0.5}, .bearing = {true, 40}}},
};

static void assert_same_coordinate(
  const char* label, mln_msg_wire_lat_lng expected, mln_msg_wire_lat_lng actual
) {
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    1e-6, expected.latitude, actual.latitude, label
  );
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    1e-6, expected.longitude, actual.longitude, label
  );
}

static void every_camera_delta_field_follows_its_convention(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 256);
  set_fixed_limits(map);
  mln_msg_camera_options start = {0};
  start.center.present = true;
  start.zoom.present = true;
  start.bearing.present = true;
  start.pitch.present = true;
  start.center.value.latitude = 10.0;
  start.center.value.longitude = 20.0;
  start.zoom.value = 4.0;
  jump(map, start);
  const mln_msg_wire_screen_point center = {.x = 128.0, .y = 128.0};

  for (size_t index = 0; index < sizeof(delta_rows) / sizeof(*delta_rows);
       index += 1) {
    const delta_row* row = &delta_rows[index];
    const mln_msg_camera_delta delta = row->delta;
    const bool pans = delta.offset.present;
    const bool anchored = delta.anchor.present;
    const mln_msg_camera before = mln_test_camera_state(map).camera;
    const mln_msg_wire_lat_lng before_center = before.center;
    const mln_msg_wire_lat_lng moved_to_center =
      pans ? coordinate_at(
               map, (
                      mln_msg_wire_screen_point
                    ){.x = center.x - delta.offset.value.x,
                      .y = center.y - delta.offset.value.y}
             )
           : before_center;
    const mln_msg_wire_lat_lng under_anchor =
      anchored ? coordinate_at(map, delta.anchor.value) : before_center;

    MLN_TEST_RPC_OK(
      mln_rpc_apply_camera_delta(&rpc.client, map, delta, rpc.mailbox, 1, NULL)
    );

    const mln_msg_camera after = mln_test_camera_state(map).camera;
    const mln_msg_wire_lat_lng after_center = after.center;
    const double expected_zoom =
      before.zoom + (delta.scale.present ? log2(delta.scale.value) : 0.0);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, expected_zoom, after.zoom, row->label
    );
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, before.bearing + delta.bearing.value, after.bearing, row->label
    );
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, before.pitch + delta.pitch.value, after.pitch, row->label
    );
    if (anchored) {
      assert_same_coordinate(
        row->label, under_anchor, coordinate_at(map, delta.anchor.value)
      );
      TEST_ASSERT_FALSE_MESSAGE(
        fabs(after_center.longitude - before_center.longitude) < 1e-6 &&
          fabs(after_center.latitude - before_center.latitude) < 1e-6,
        row->label
      );
    } else {
      assert_same_coordinate(row->label, moved_to_center, after_center);
    }
  }

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static mln_msg_wire_screen_point projected_pixel(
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

// A two-finger gesture passes its centroid movement as offset and its new
// centroid as anchor.
static void an_immediate_anchored_pan_keeps_the_dragged_coordinate(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 256);
  set_fixed_limits(map);
  mln_msg_camera_options start = {0};
  start.center.present = true;
  start.zoom.present = true;
  start.center.value.latitude = 10.0;
  start.center.value.longitude = 20.0;
  start.zoom.value = 4.0;
  jump(map, start);
  const mln_msg_wire_screen_point offset = {.x = 30.0, .y = -20.0};
  const mln_msg_wire_screen_point anchor = {.x = 64.0, .y = 192.0};
  const mln_msg_wire_lat_lng dragged = coordinate_at(
    map, (mln_msg_wire_screen_point){
           .x = anchor.x - offset.x, .y = anchor.y - offset.y
         }
  );
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_test_drain_all(runtime);
  mln_view_map_snapshot before = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &before, NULL));

  const mln_msg_camera_delta delta = {
    .offset = {true, offset},
    .anchor = {true, anchor},
    .scale = {true, 2.0},
    .bearing = {true, 20.0},
  };
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_apply_camera_delta(&rpc.client, map, delta, rpc.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  mln_view_map_snapshot applied = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &applied, NULL));
  TEST_ASSERT_EQUAL_UINT64(rpc.reply.generation, applied.generation);
  mln_test_rpc_close(&rpc);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 5.0, applied.view.camera.zoom);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 20.0, applied.view.camera.bearing);

  const mln_msg_wire_screen_point kept = projected_pixel(map, dragged);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, anchor.x, kept.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, anchor.y, kept.y);

  MLN_TEST_OK(mln_test_map_fence(map));
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT64(
    before.latest_render_update_generation + 1,
    snapshot.latest_render_update_generation
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static mln_msg_geo_bounds bounds_for_camera(
  mln_map map, const mln_msg_camera_options* camera
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_lat_lng_bounds_for_camera(
    &rpc.client, map, *camera, rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
  mln_msg_geo_bounds result = {0};
  TEST_ASSERT_TRUE(mln_wire_read_geo_bounds(&reader, &result));
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  mln_test_rpc_close(&rpc);
  return result;
}

static void camera_fits_round_trip_through_the_visible_bounds(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  set_fixed_limits(map);
  const mln_msg_geo_bounds region = {
    .southwest = {.latitude = 35.0, .longitude = -125.0},
    .northeast = {.latitude = 39.0, .longitude = -120.0},
  };

  mln_msg_camera_fit fit = {
    .area = {.kind = MLN_FIT_AREA_BOUNDS, .data.bounds_value = region}
  };
  const mln_msg_camera_options fitted = mln_test_camera_for(map, fit);
  TEST_ASSERT_TRUE(fitted.center.present);
  TEST_ASSERT_TRUE(fitted.zoom.present);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, -122.5, fitted.center.value.longitude);

  const mln_msg_geo_bounds visible = bounds_for_camera(map, &fitted);
  TEST_ASSERT_TRUE(
    visible.southwest.latitude <= region.southwest.latitude + 1e-6
  );
  TEST_ASSERT_TRUE(
    visible.southwest.longitude <= region.southwest.longitude + 1e-6
  );
  TEST_ASSERT_TRUE(
    visible.northeast.latitude >= region.northeast.latitude - 1e-6
  );
  TEST_ASSERT_TRUE(
    visible.northeast.longitude >= region.northeast.longitude - 1e-6
  );

  const mln_msg_wire_lat_lng corners[] = {region.southwest, region.northeast};
  const mln_msg_camera_options coordinate_fit = mln_test_camera_for(
    map,
    (mln_msg_camera_fit){
      .area = {
        .kind = MLN_FIT_AREA_COORDINATES, .data.coordinates_value = {corners, 2}
      }
    }
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, fitted.center.value.latitude, coordinate_fit.center.value.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, fitted.center.value.longitude, coordinate_fit.center.value.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, fitted.zoom.value, coordinate_fit.zoom.value);

  const mln_msg_camera_options geometry_fit = mln_test_camera_for(
    map, (mln_msg_camera_fit){
           .area = {
             .kind = MLN_FIT_AREA_GEOMETRY_JSON,
             .data.geometry_json_value = MLN_JSON_LITERAL(
               "{\"type\":\"LineString\",\"coordinates\":[[-125,35],[-120,39]]}"
             )
           }
         }
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, fitted.center.value.latitude, geometry_fit.center.value.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, fitted.center.value.longitude, geometry_fit.center.value.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, fitted.zoom.value, geometry_fit.zoom.value);

  // A margin leaves less of the view for the region, so the fit zooms out.
  fit.margin = (mln_msg_option_edge_insets){true, {64, 64, 64, 64}};
  fit.bearing = (mln_msg_option_f64){true, 5};
  fit.pitch = (mln_msg_option_f64){true, 15};
  const mln_msg_camera_options inset = mln_test_camera_for(map, fit);
  TEST_ASSERT_LESS_THAN_DOUBLE(fitted.zoom.value, inset.zoom.value);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 5.0, inset.bearing.value);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 15.0, inset.pitch.value);

  const mln_msg_camera current = mln_test_camera_state(map).camera;
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 0.0, current.zoom);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Wider than it is tall, so a map's width and height limit its fit
// differently.
static const mln_msg_geo_bounds fit_region = {
  .southwest = {.latitude = 35.0, .longitude = -125.0},
  .northeast = {.latitude = 39.0, .longitude = -115.0},
};

static const char* const fit_area_labels[] = {
  "bounds", "coordinates", "geometry"
};

static mln_msg_fit_area fit_area(size_t index) {
  static const mln_msg_wire_lat_lng corners[] = {{35, -125}, {39, -115}};
  const mln_msg_fit_area areas[] = {
    {.kind = MLN_FIT_AREA_BOUNDS, .data.bounds_value = fit_region},
    {.kind = MLN_FIT_AREA_COORDINATES, .data.coordinates_value = {corners, 2}},
    {.kind = MLN_FIT_AREA_GEOMETRY_JSON,
     .data.geometry_json_value = MLN_JSON_LITERAL(
       "{\"type\":\"LineString\",\"coordinates\":[[-125,35],[-115,39]]}"
     )},
  };
  return areas[index];
}

static void assert_camera_matches_fit(
  const mln_msg_camera* camera, const mln_msg_camera_options* fit,
  const char* label
) {
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    1e-9, fit->center.value.latitude, camera->center.latitude, label
  );
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    1e-9, fit->center.value.longitude, camera->center.longitude, label
  );
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-9, fit->zoom.value, camera->zoom, label);
}

static void a_fit_command_moves_the_camera_where_the_query_fits(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  set_fixed_limits(map);
  mln_msg_fit_camera update = {0};
  update.fit.focus.present = true;
  update.fit.bearing.present = true;
  update.fit.pitch.present = true;
  update.fit.focus.value = (mln_msg_focus){.x = 0.5, .y = 0.75};
  update.fit.bearing.value = 5.0;
  update.fit.pitch.value = 15.0;
  mln_msg_camera_options start = {0};
  start.center.present = true;
  start.zoom.present = true;
  start.bearing.present = true;
  start.pitch.present = true;
  start.focus.present = true;
  start.focus.value = (mln_msg_focus){.x = 0.5, .y = 0.5};
  for (size_t index = 0; index < 3; index += 1) {
    const char* label = fit_area_labels[index];
    jump(map, start);
    update.fit.area = fit_area(index);
    const mln_msg_camera_options fit = mln_test_camera_for(map, update.fit);
    MLN_TEST_RPC_OK(
      mln_rpc_fit_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
    );
    const mln_msg_camera camera = mln_test_camera_state(map).camera;
    assert_camera_matches_fit(&camera, &fit, label);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-9, 5.0, camera.bearing, label);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-9, 15.0, camera.pitch, label);
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(0.75, camera.focus.y, label);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Asserts that the map shows the fit region inside the view inset by `frame`,
// touching at least one of its edges.
static void assert_region_framed(
  mln_map map, mln_msg_edge_insets frame, uint32_t side, const char* label
) {
  const mln_msg_wire_lat_lng corners[] = {
    fit_region.southwest,
    {.latitude = fit_region.southwest.latitude,
     .longitude = fit_region.northeast.longitude},
    fit_region.northeast,
    {.latitude = fit_region.northeast.latitude,
     .longitude = fit_region.southwest.longitude},
  };
  const double left = frame.left;
  const double top = frame.top;
  const double right = side - frame.right;
  const double bottom = side - frame.bottom;
  bool touching = false;
  for (size_t index = 0; index < 4; index += 1) {
    mln_msg_projected_point projected = {0};
    MLN_TEST_OK(mln_test_project(
      map,
      (mln_msg_project_coordinates){
        .coordinates =
          {&(mln_msg_wire_lat_lng){
             corners[index].latitude, corners[index].longitude
           },
           1}
      },
      &projected, NULL
    ));
    const mln_msg_wire_screen_point point = {
      projected.point.x, projected.point.y
    };
    TEST_ASSERT_TRUE_MESSAGE(point.x >= left - 1e-6, label);
    TEST_ASSERT_TRUE_MESSAGE(point.x <= right + 1e-6, label);
    TEST_ASSERT_TRUE_MESSAGE(point.y >= top - 1e-6, label);
    TEST_ASSERT_TRUE_MESSAGE(point.y <= bottom + 1e-6, label);
    touching = touching || fabs(point.x - left) < 1e-6 ||
               fabs(point.x - right) < 1e-6 || fabs(point.y - top) < 1e-6 ||
               fabs(point.y - bottom) < 1e-6;
  }
  TEST_ASSERT_TRUE_MESSAGE(touching, label);
}

static void set_padding(mln_map map, mln_msg_edge_insets padding) {
  mln_msg_map_settings options = {0};
  options.padding.present = true;
  options.padding.value = padding;
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
}

// A fit frames the area in the map's visible area, such as what a bottom
// sheet leaves, less the margin, with the area's middle at the camera's focus.
// The query reports the focus with the rest of the view it computed.
static void a_fit_frames_the_area_in_the_visible_area_less_the_margin(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  const mln_msg_edge_insets sheet = {.top = 200};
  set_padding(map, sheet);

  mln_msg_fit_camera update = {0};
  update.fit.margin.present = true;
  update.fit.margin.value =
    (mln_msg_edge_insets){.top = 20, .left = 20, .bottom = 20, .right = 20};
  const mln_msg_edge_insets frame = {
    .top = 220, .left = 20, .bottom = 20, .right = 20
  };
  for (size_t index = 0; index < 3; index += 1) {
    const char* label = fit_area_labels[index];
    update.fit.area = fit_area(index);
    const mln_msg_camera_options fit = mln_test_camera_for(map, update.fit);
    TEST_ASSERT_TRUE_MESSAGE(
      fit.center.present && fit.zoom.present && fit.focus.present &&
        fit.bearing.present && fit.pitch.present,
      label
    );
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(0.5, fit.focus.value.x, label);
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(0.5, fit.focus.value.y, label);

    MLN_TEST_RPC_OK(
      mln_rpc_fit_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
    );
    const mln_msg_camera camera = mln_test_camera_state(map).camera;
    assert_camera_matches_fit(&camera, &fit, label);
    mln_view_map_snapshot snapshot = {0};
    MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
    TEST_ASSERT_EQUAL_MEMORY_MESSAGE(
      &sheet, &snapshot.view.viewport.padding, sizeof(sheet), label
    );
    assert_region_framed(map, frame, 512, label);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A fit with a center draws that location at the focal point and zooms as far
// as every corner of the area stays in the visible area less the margin.
static void a_fit_with_a_center_draws_it_at_the_focal_point(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  const mln_msg_wire_lat_lng center = {.latitude = 36.0, .longitude = -121.0};
  mln_msg_fit_camera update = {0};
  update.fit.center.present = true;
  update.fit.focus.present = true;
  update.fit.margin.present = true;
  update.fit.center.value = center;
  update.fit.focus.value = (mln_msg_focus){.x = 0.5, .y = 0.75};
  update.fit.margin.value =
    (mln_msg_edge_insets){.top = 16, .left = 16, .bottom = 16, .right = 16};
  for (size_t index = 0; index < 3; index += 1) {
    const char* label = fit_area_labels[index];
    update.fit.area = fit_area(index);
    const mln_msg_camera_options fit = mln_test_camera_for(map, update.fit);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, center.latitude, fit.center.value.latitude, label
    );
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, center.longitude, fit.center.value.longitude, label
    );
    TEST_ASSERT_EQUAL_DOUBLE_MESSAGE(0.75, fit.focus.value.y, label);

    MLN_TEST_RPC_OK(
      mln_rpc_fit_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
    );
    const mln_msg_wire_screen_point drawn = projected_pixel(map, center);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-6, 256.0, drawn.x, label);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1e-6, 384.0, drawn.y, label);
    assert_region_framed(map, update.fit.margin.value, 512, label);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// One coordinate has no extent to fill the view with, so its fit stops at
// the maximum zoom.
static void a_fit_of_one_coordinate_stops_at_the_maximum_zoom(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  const mln_msg_wire_lat_lng point = {.latitude = 37.0, .longitude = -120.0};
  const mln_msg_camera_options camera = mln_test_camera_for(
    map, (mln_msg_camera_fit){
           .area =
             {.kind = MLN_FIT_AREA_COORDINATES,
              .data.coordinates_value = {&point, 1}},
           .max_zoom = {true, 15},
         }
  );
  TEST_ASSERT_EQUAL_DOUBLE(15.0, camera.zoom.value);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 37.0, camera.center.value.latitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, -120.0, camera.center.value.longitude);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The command resolves its camera when the map runs it, so it fits the size
// that a resize sent just before it leaves.
static void a_fit_command_fits_the_map_that_earlier_commands_leave(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  mln_msg_fit_camera update = {0};
  for (size_t index = 0; index < 3; index += 1) {
    const char* label = fit_area_labels[index];
    MLN_TEST_RPC_OK(mln_test_resize(
      map,
      (mln_msg_logical_extent){
        .width = 512, .height = 512, .scale_factor = 1.0
      },
      &rpc
    ));
    update.fit.area = fit_area(index);
    const mln_msg_camera_options square = mln_test_camera_for(map, update.fit);

    MLN_TEST_OK(mln_test_resize(
      map,
      (mln_msg_logical_extent){
        .width = 1024, .height = 512, .scale_factor = 1.0
      },
      NULL
    ));
    MLN_TEST_RPC_OK(
      mln_rpc_fit_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
    );
    const mln_msg_camera camera = mln_test_camera_state(map).camera;
    const mln_msg_camera_options wide = mln_test_camera_for(map, update.fit);
    assert_camera_matches_fit(&camera, &wide, label);
    TEST_ASSERT_GREATER_THAN_DOUBLE_MESSAGE(
      square.zoom.value + 0.5, camera.zoom, label
    );
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct room_row {
  const char* label;
  mln_msg_edge_insets padding;
  mln_msg_edge_insets margin;
  mln_msg_focus focus;
  mln_status expected;
} room_row;

static const room_row room_rows[] = {
  {"padding fills the width",
   {.top = 0, .left = 256, .bottom = 0, .right = 256},
   {0},
   {.x = 0.5, .y = 0.5},
   MLN_STATUS_INVALID_ARGUMENT},
  {"padding passes the height",
   {.top = 400, .left = 0, .bottom = 200, .right = 0},
   {0},
   {.x = 0.5, .y = 0.5},
   MLN_STATUS_INVALID_ARGUMENT},
  {"padding and margin together fill the width",
   {.top = 0, .left = 256, .bottom = 0, .right = 0},
   {.top = 0, .left = 0, .bottom = 0, .right = 256},
   {.x = 0.5, .y = 0.5},
   MLN_STATUS_INVALID_ARGUMENT},
  {"the margin covers the focal point",
   {0},
   {.top = 0, .left = 16, .bottom = 0, .right = 0},
   {.x = 0.0, .y = 0.5},
   MLN_STATUS_INVALID_ARGUMENT},
  {"just under the width and height",
   {.top = 255.5, .left = 255.5, .bottom = 255.5, .right = 255.5},
   {0},
   {.x = 0.5, .y = 0.5},
   MLN_STATUS_OK},
};

static void fits_reject_a_frame_with_no_room_around_the_focal_point(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  const size_t row_count = sizeof(room_rows) / sizeof(*room_rows);
  for (size_t row_index = 0; row_index < row_count; row_index += 1) {
    const room_row* row = &room_rows[row_index];
    set_padding(map, row->padding);
    mln_msg_fit_camera update = {0};
    update.fit.margin.present = true;
    update.fit.focus.present = true;
    update.fit.margin.value = row->margin;
    update.fit.focus.value = row->focus;
    for (size_t index = 0; index < 3; index += 1) {
      char label[96];
      snprintf(
        label, sizeof(label), "%s, %s", row->label, fit_area_labels[index]
      );
      update.fit.area = fit_area(index);
      MLN_TEST_RPC_EXPECT(
        row->expected, "",
        mln_rpc_camera_for_area(
          &rpc.client, map, update.fit, rpc.mailbox, 1, NULL
        )
      );
      const mln_msg_camera before = mln_test_camera_state(map).camera;
      MLN_TEST_RPC_EXPECT(
        row->expected, row->expected == MLN_STATUS_OK ? "" : "room",
        mln_rpc_fit_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
      );
      if (row->expected != MLN_STATUS_OK) {
        const mln_msg_camera after = mln_test_camera_state(map).camera;
        TEST_ASSERT_EQUAL_MEMORY_MESSAGE(
          &before, &after, sizeof(before), label
        );
      }
    }
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void visible_bounds_unwrap_across_the_antimeridian(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  mln_msg_camera_options camera = {0};
  camera.center.present = true;
  camera.zoom.present = true;
  camera.center.value.latitude = 0.0;
  // A center on the antimeridian itself unprojects to 180 or -180 depending
  // on floating-point rounding, which flips the hull to the other side, so the
  // center sits just west of it.
  camera.center.value.longitude = 170.0;
  camera.zoom.value = 1.0;

  // At zoom 1 the world is 1024 pixels wide, so 512 pixels span 180 degrees.
  const mln_msg_geo_bounds hull = bounds_for_camera(map, &camera);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 80.0, hull.southwest.longitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 260.0, hull.northeast.longitude);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void visible_bounds_hold_every_corner_of_a_rotated_view(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  set_fixed_limits(map);
  mln_msg_camera_options camera = {0};
  camera.center.present = true;
  camera.zoom.present = true;
  camera.bearing.present = true;
  camera.center.value =
    (mln_msg_wire_lat_lng){.latitude = 0.0, .longitude = 0.0};
  camera.zoom.value = 3.0;
  camera.bearing.value = 0.0;
  const mln_msg_geo_bounds upright = bounds_for_camera(map, &camera);

  // At zoom 3 the world is 4096 pixels wide, so 512 pixels span 45 degrees.
  // Turned 45 degrees, the square view's corners reach sqrt(2) times as far.
  camera.bearing.value = 45.0;
  const mln_msg_geo_bounds rotated = bounds_for_camera(map, &camera);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, 45.0, upright.northeast.longitude - upright.southwest.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, 45.0 * sqrt(2.0),
    rotated.northeast.longitude - rotated.southwest.longitude
  );
  TEST_ASSERT_GREATER_THAN_DOUBLE(
    upright.northeast.latitude, rotated.northeast.latitude
  );
  TEST_ASSERT_LESS_THAN_DOUBLE(
    upright.southwest.latitude, rotated.southwest.latitude
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static double jumped_longitude(mln_map map, double longitude) {
  mln_msg_camera_options camera = {0};
  camera.center.present = true;
  camera.zoom.present = true;
  camera.center.value.latitude = 0.0;
  camera.center.value.longitude = longitude;
  camera.zoom.value = 2.0;
  jump(map, camera);
  return mln_test_camera_state(map).camera.center.longitude;
}

static mln_view_camera_settings read_camera_settings(
  mln_runtime runtime, mln_map map
) {
  MLN_TEST_OK(mln_test_map_fence(map));
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  return snapshot.camera_settings;
}

static void camera_calls_reject_what_they_cannot_express(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  {
    mln_rpc_client client = {0};
    MLN_TEST_INVALID(mln_rpc_camera(&client, map, 0, 0, NULL));
    const mln_msg_camera_update invalid[] = {
      {.mode = UINT32_MAX},
      {.camera.center = {true, {91, 0}}},
      {.camera.zoom = {true, NAN}},
      {.camera.focus = {true, {1.1, 0}}},
      {.camera.focus = {true, {0, NAN}}},
      {.camera.anchor = {true, {NAN, 0}}},
      {.animation.duration_ms = {true, 1e100}},
      {.animation.max_duration_ms = {true, -1}},
      {.animation.velocity = {true, 0}},
      {.animation.easing = {true, {-0.1, 0, 1, 1}}},
      {.end_token = {true, 1}},
    };
    for (size_t i = 0; i < sizeof(invalid) / sizeof(*invalid); ++i) {
      MLN_TEST_INVALID(
        mln_rpc_update_camera(&client, map, invalid[i], 0, 0, NULL)
      );
    }
    const mln_msg_camera_delta deltas[] = {
      {.offset = {true, {INFINITY, 0}}},
      {.scale = {true, 0}},
      {.bearing = {true, INFINITY}},
      {.anchor.present = true},
      {.offset.present = true,
       .scale = {true, 2},
       .bearing = {true, 20},
       .anchor.present = true,
       .animation.duration_ms = {true, 300}},
    };
    for (size_t i = 0; i < sizeof(deltas) / sizeof(*deltas); ++i) {
      MLN_TEST_INVALID(
        mln_rpc_apply_camera_delta(&client, map, deltas[i], 0, 0, NULL)
      );
    }
    const mln_msg_fit_camera fits[] = {
      {.mode = UINT32_MAX},
      {.fit.focus = {true, {-0.5, 0}}},
      {.fit.center = {true, {100, 0}}},
      {.fit.margin = {true, {-1, 0, 0, 0}}},
      {.fit.max_zoom = {true, NAN}},
      {.fit.pitch = {true, NAN}},
      {.fit.bearing = {true, NAN}},
      {.animation.velocity = {true, 0}},
      {.fit.area.kind = UINT32_MAX},
      {.fit.area.kind = MLN_FIT_AREA_COORDINATES},
      {.fit.area =
         {.kind = MLN_FIT_AREA_GEOMETRY_JSON,
          .data.geometry_json_value = MLN_JSON_LITERAL("{")}},
      {.fit.area = {
         .kind = MLN_FIT_AREA_GEOMETRY_JSON,
         .data.geometry_json_value =
           MLN_JSON_LITERAL("{\"type\":\"MultiPoint\",\"coordinates\":[]}")
       }},
    };
    mln_test_rpc query = mln_test_rpc_open();
    for (size_t i = 0; i < sizeof(fits) / sizeof(*fits); ++i) {
      MLN_TEST_INVALID(mln_rpc_fit_camera(&client, map, fits[i], 0, 0, NULL));
      if (
        fits[i].mode == MLN_CAMERA_MODE_JUMP &&
        !fits[i].animation.velocity.present
      )
        MLN_TEST_INVALID(mln_rpc_camera_for_area(
          &client, map, fits[i].fit, query.mailbox, 1, NULL
        ));
    }
    mln_test_rpc_close(&query);
    mln_rpc_close(&client);
  }
  {
    const mln_msg_map_settings options = {
      .min_zoom = {true, 10}, .max_zoom = {true, 5}
    };
    MLN_TEST_INVALID(
      mln_test_submit_settings(map, options, MLN_TEST_DIAGNOSTIC)
    );
    TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "min_zoom"));
  }
  {
    mln_rpc_client client = {0};
    mln_msg_free_camera_options options = {.position = {true, {0, 0, NAN}}};
    MLN_TEST_INVALID(
      mln_rpc_set_free_camera_options(&client, map, options, 0, 0, NULL)
    );
    options = (mln_msg_free_camera_options){.orientation = {.present = true}};
    MLN_TEST_INVALID(mln_rpc_set_free_camera_options(
      &client, map, options, 0, 0, MLN_TEST_DIAGNOSTIC
    ));
    TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "zero length"));
    mln_rpc_close(&client);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Starts a camera update toward zoom 1 from zoom 0, and reads the zoom once the
// command has started.
static double zoom_after(mln_map map, mln_msg_camera_update update) {
  mln_msg_camera_options start = {0};
  start.zoom.present = true;
  start.zoom.value = 0.0;
  jump(map, start);
  update.camera.zoom.present = true;
  update.camera.zoom.value = 1.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  const double zoom = mln_test_camera_state(map).camera.zoom;
  MLN_TEST_RPC_OK(mln_rpc_cancel_camera_transitions(
    &rpc.client, map, (mln_msg_option_u64){0}, rpc.mailbox, 1, NULL
  ));
  return zoom;
}

// A fly animation longer than its max_duration_ms, or too slow to time at all,
// moves the camera at once. The durations that animate are long enough that
// the camera can't have reached the target when the zoom is read.
static void flights_too_long_to_run_jump(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = create_square_map(runtime, 512);
  mln_msg_camera_update update = {0};
  update.mode = MLN_CAMERA_MODE_FLY;

  update.animation.velocity.present = true;
  update.animation.velocity.value = nextafter(0.0, 1.0);
  TEST_ASSERT_EQUAL_DOUBLE(1.0, zoom_after(map, update));
  update.animation.velocity.value = 1e-9;
  TEST_ASSERT_LESS_THAN_DOUBLE(1.0, zoom_after(map, update));
  update.animation.max_duration_ms.present = true;
  update.animation.max_duration_ms.value = 1000.0;
  TEST_ASSERT_EQUAL_DOUBLE(1.0, zoom_after(map, update));

  update.animation = (mln_msg_animation){
    .duration_ms.present = true, .max_duration_ms.present = true
  };
  update.animation.duration_ms.value = 1e9;
  update.animation.max_duration_ms.value = 1e9 - 1.0;
  TEST_ASSERT_EQUAL_DOUBLE(1.0, zoom_after(map, update));
  update.animation.max_duration_ms.value = 1e9;
  TEST_ASSERT_LESS_THAN_DOUBLE(1.0, zoom_after(map, update));

  update.mode = MLN_CAMERA_MODE_EASE;
  update.animation.max_duration_ms.value = 1.0;
  TEST_ASSERT_LESS_THAN_DOUBLE(1.0, zoom_after(map, update));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The unbounded state is distinct from world bounds, which the
// southwest/northeast pair alone cannot express: world bounds stop a jump that
// unbounded lets into the next copy of the world.
static void unbounded_and_world_bounds_stay_distinct(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_camera_settings snapshot = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_UINT32(MLN_CAMERA_BOUNDS_UNBOUNDED, snapshot.bounds.kind);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 200.0, jumped_longitude(map, 200.0));

  const mln_msg_map_settings world = {
    .bounds = {
      true,
      {.kind = MLN_CAMERA_BOUNDS_BOUNDED,
       .data.bounded_value = {{-90, -180}, {90, 180}}}
    }
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, world, rpc.mailbox, 1, NULL)
  );
  snapshot = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_UINT32(MLN_CAMERA_BOUNDS_BOUNDED, snapshot.bounds.kind);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, 180.0, snapshot.bounds.data.bounded_value.northeast.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 180.0, jumped_longitude(map, 200.0));

  const mln_msg_map_settings unbounded = {
    .bounds = {true, {.kind = MLN_CAMERA_BOUNDS_UNBOUNDED}}
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, unbounded, rpc.mailbox, 1, NULL)
  );
  snapshot = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_UINT32(MLN_CAMERA_BOUNDS_UNBOUNDED, snapshot.bounds.kind);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 200.0, jumped_longitude(map, 200.0));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void camera_detents_and_notches_round_trip_atomically(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_camera_settings settings = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_DOUBLE(360.0, settings.detents.bearing.spacing);
  TEST_ASSERT_EQUAL_DOUBLE(12.0, settings.detents.bearing.width);
  TEST_ASSERT_EQUAL_DOUBLE(0.5, settings.detents.bearing.strength);
  TEST_ASSERT_EQUAL_DOUBLE(7.0, settings.detents.bearing.snap_tolerance);
  TEST_ASSERT_EQUAL_DOUBLE(300.0, settings.detents.bearing.snap_duration_ms);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, settings.detents.zoom.snap_tolerance);
  TEST_ASSERT_EQUAL_size_t(1, settings.notches.bearing.count);
  mln_msg_axis_notch notch;
  TEST_ASSERT_TRUE(
    mln_wire_read_axis_notch(&settings.notches.bearing.items, &notch)
  );
  TEST_ASSERT_EQUAL_DOUBLE(360.0, notch.spacing);

  const mln_msg_axis_notch notches[9] = {
    {.spacing = 90.0, .kind = 3}, {.spacing = 45.0, .offset = 5.0, .kind = 4}
  };
  mln_msg_map_settings options = {
    .detents =
      {true,
       {.bearing =
          {.spacing = 360,
           .width = 15,
           .strength = 1.5,
           .snap_tolerance = 5,
           .snap_duration_ms = 250}}},
    .notches = {true, {.bearing = {notches, 2}}}
  };
  MLN_TEST_INVALID(mln_test_submit_settings(map, options, NULL));
  options.detents.value.bearing.strength = 0.4;
  options.notches.value.bearing.count = 9;
  MLN_TEST_INVALID(mln_test_submit_settings(map, options, MLN_TEST_DIAGNOSTIC));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "too many notches"));
  options.notches.value.bearing.count = 3;
  MLN_TEST_INVALID(mln_test_submit_settings(map, options, NULL));
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_DOUBLE(12.0, settings.detents.bearing.width);
  TEST_ASSERT_EQUAL_size_t(1, settings.notches.bearing.count);

  options.notches.value.bearing.count = 2;
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_DOUBLE(15.0, settings.detents.bearing.width);
  TEST_ASSERT_EQUAL_DOUBLE(0.4, settings.detents.bearing.strength);
  TEST_ASSERT_EQUAL_DOUBLE(5.0, settings.detents.bearing.snap_tolerance);
  TEST_ASSERT_EQUAL_DOUBLE(250.0, settings.detents.bearing.snap_duration_ms);
  TEST_ASSERT_EQUAL_size_t(2, settings.notches.bearing.count);
  TEST_ASSERT_TRUE(
    mln_wire_read_axis_notch(&settings.notches.bearing.items, &notch)
  );
  TEST_ASSERT_EQUAL_UINT32(3, notch.kind);
  TEST_ASSERT_TRUE(
    mln_wire_read_axis_notch(&settings.notches.bearing.items, &notch)
  );
  TEST_ASSERT_EQUAL_UINT32(4, notch.kind);
  TEST_ASSERT_EQUAL_DOUBLE(5, notch.offset);
  options.notches.present = false;
  options.detents.value = (mln_msg_camera_detents){
    .pitch = {.spacing = 15, .width = -1, .strength = 0}
  };
  MLN_TEST_INVALID(mln_test_submit_settings(map, options, NULL));
  options.detents.value.pitch = (mln_msg_axis_detent){
    .spacing = 15,
    .offset = 2,
    .width = 0,
    .strength = 0.5,
    .snap_tolerance = 0.0,
    .snap_duration_ms = 100.0
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_DOUBLE(15, settings.detents.pitch.spacing);
  TEST_ASSERT_EQUAL_DOUBLE(2, settings.detents.pitch.offset);
  TEST_ASSERT_EQUAL_DOUBLE(0, settings.detents.pitch.width);
  TEST_ASSERT_EQUAL_DOUBLE(0.5, settings.detents.pitch.strength);
  TEST_ASSERT_EQUAL_DOUBLE(0, settings.detents.pitch.snap_tolerance);
  TEST_ASSERT_EQUAL_DOUBLE(100, settings.detents.pitch.snap_duration_ms);

  options.detents.value = (mln_msg_camera_detents){0};
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_EQUAL_DOUBLE(0, settings.detents.bearing.width);
  TEST_ASSERT_EQUAL_DOUBLE(0, settings.detents.bearing.snap_tolerance);
  TEST_ASSERT_EQUAL_size_t(2, settings.notches.bearing.count);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void camera_momentum_and_detents_round_trip_atomically(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_camera_settings settings = read_camera_settings(runtime, map);
  TEST_ASSERT_TRUE(settings.momentum.pan.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_MOMENTUM_MODEL_FRICTION, settings.momentum.pan.value.model.kind
  );
  TEST_ASSERT_EQUAL_DOUBLE(
    140.0, settings.momentum.pan.value.model.data.friction_value.half_life_ms
  );
  TEST_ASSERT_EQUAL_DOUBLE(200.0, settings.momentum.pan.value.min_speed);
  TEST_ASSERT_EQUAL_DOUBLE(10000.0, settings.momentum.pan.value.max_speed);

  // Invalid momentum or detent rejects atomically without mutating either.
  mln_msg_map_settings options = {
    .momentum.present = true,
    .momentum.value.pan.present = true,
    .momentum.value.pan.value =
      {
        .model.kind = MLN_MOMENTUM_MODEL_CURVE,
        .model.data.curve_value =
          {
            .reference_speed = 1000.0,
            .duration_ms = -10.0,
            .duration_exponent = 0.7362676,
            .easing = {.x1 = 0.175, .y1 = 0.35, .x2 = 0.35, .y2 = 1.0},
          },
        .min_speed = 50.0,
        .max_speed = INFINITY,
        .max_distance = INFINITY,
      },
    .detents.present = true,
    .detents.value.zoom = {
      .spacing = 1.0,
      .width = 0.15,
      .strength = 0.5,
      .snap_tolerance = 0.5,
      .snap_duration_ms = 200.0
    },
  };
  MLN_TEST_INVALID(mln_test_submit_settings(map, options, NULL));
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_TRUE(settings.momentum.pan.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_MOMENTUM_MODEL_FRICTION, settings.momentum.pan.value.model.kind
  );
  TEST_ASSERT_EQUAL_DOUBLE(0.0, settings.detents.zoom.snap_tolerance);

  // Valid curve momentum and detents round-trip through the snapshot.
  options.momentum.value.pan.value.model.data.curve_value.duration_ms = 600.0;
  options.detents.value.pitch = (mln_msg_axis_detent){
    .spacing = 15.0,
    .offset = 2.0,
    .snap_tolerance = 0.0,
    .snap_duration_ms = 100.0
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_TRUE(settings.momentum.pan.present);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_MOMENTUM_MODEL_CURVE, settings.momentum.pan.value.model.kind
  );
  TEST_ASSERT_EQUAL_DOUBLE(
    600.0, settings.momentum.pan.value.model.data.curve_value.duration_ms
  );
  TEST_ASSERT_EQUAL_DOUBLE(50.0, settings.momentum.pan.value.min_speed);
  TEST_ASSERT_FALSE(settings.momentum.zoom.present);
  TEST_ASSERT_EQUAL_DOUBLE(1.0, settings.detents.zoom.spacing);
  TEST_ASSERT_EQUAL_DOUBLE(0.5, settings.detents.zoom.snap_tolerance);
  TEST_ASSERT_EQUAL_DOUBLE(15.0, settings.detents.pitch.spacing);
  TEST_ASSERT_EQUAL_DOUBLE(2.0, settings.detents.pitch.offset);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, settings.detents.pitch.snap_tolerance);
  TEST_ASSERT_EQUAL_DOUBLE(100.0, settings.detents.pitch.snap_duration_ms);

  // Zeroing disables momentum and detents.
  options.momentum.value = (mln_msg_camera_momentum){0};
  options.detents.value = (mln_msg_camera_detents){0};
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, options, rpc.mailbox, 1, NULL)
  );
  settings = read_camera_settings(runtime, map);
  TEST_ASSERT_FALSE(settings.momentum.pan.present);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, settings.detents.zoom.spacing);
  TEST_ASSERT_EQUAL_DOUBLE(0.0, settings.detents.bearing.spacing);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(camera_detents_and_notches_round_trip_atomically);
  RUN_TEST(camera_momentum_and_detents_round_trip_atomically);
  RUN_TEST(camera_calls_reject_what_they_cannot_express);
  RUN_TEST(flights_too_long_to_run_jump);
  RUN_TEST(every_camera_field_round_trips_through_the_snapshot);
  RUN_TEST(queued_immediate_deltas_compose_exactly);
  RUN_TEST(every_camera_delta_field_follows_its_convention);
  RUN_TEST(an_immediate_anchored_pan_keeps_the_dragged_coordinate);
  RUN_TEST(camera_fits_round_trip_through_the_visible_bounds);
  RUN_TEST(a_fit_command_moves_the_camera_where_the_query_fits);
  RUN_TEST(a_fit_frames_the_area_in_the_visible_area_less_the_margin);
  RUN_TEST(a_fit_with_a_center_draws_it_at_the_focal_point);
  RUN_TEST(a_fit_of_one_coordinate_stops_at_the_maximum_zoom);
  RUN_TEST(a_fit_command_fits_the_map_that_earlier_commands_leave);
  RUN_TEST(fits_reject_a_frame_with_no_room_around_the_focal_point);
  RUN_TEST(visible_bounds_unwrap_across_the_antimeridian);
  RUN_TEST(visible_bounds_hold_every_corner_of_a_rotated_view);
  RUN_TEST(unbounded_and_world_bounds_stay_distinct);
}
