// A rendered frame's view, and what a frame gated on a command's render update
// draws.

#include <math.h>

#include "support/frames.h"
#include "support/style.h"
#include "support/test_support.h"
#include "support/view.h"

enum { side = 64 };

// One red circle on black, in a source tiled to its highest zoom so that tile
// quantization stays far below a pixel, and tiled inline so that every frame
// draws it.
static const char circle_style[] =
  "{\"version\":8,\"sources\":{\"dot\":{\"type\":\"geojson\","
  "\"maxzoom\":24,\"data\":{\"type\":\"Point\",\"coordinates\":[20,10]}}},"
  "\"layers\":[{\"id\":\"base\",\"type\":\"background\",\"paint\":"
  "{\"background-color\":\"#000000\"}},{\"id\":\"dot\",\"type\":\"circle\","
  "\"source\":\"dot\",\"paint\":{\"circle-color\":\"#ff0000\","
  "\"circle-radius\":4}}],\"transition\":{\"duration\":0,\"delay\":0}}";

static const mln_msg_wire_lat_lng dot = {.latitude = 10.0, .longitude = 20.0};

static void prepare(mln_map map) {
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(circle_style));
  MLN_TEST_RPC_OK(mln_rpc_set_style_source_options(
    &rpc.client, map,
    (mln_msg_source_options){
      .source_id = MLN_BUFFER_LITERAL("dot"), .synchronous_tiling = {true, true}
    },
    rpc.mailbox, 1, NULL
  ));
}

static mln_test_frame_batch* draw(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_render_demand_forced(fixture, token);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, batch->results[0].disposition
  );
  TEST_ASSERT_TRUE(batch->results[0].view.present);
  return batch;
}

static mln_msg_frame_result render_frame(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_frame_batch* batch = draw(fixture, token);
  mln_msg_frame_result result = batch->results[0];
  mln_test_free_frames(batch);
  return result;
}

// Requests a demand that waits for the map's next update and returns the
// frame that draws it.
static mln_msg_frame_result render_update(
  const mln_test_render_fixture* fixture, uint64_t token,
  mln_test_frame_batch** keep
) {
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
  demand.token = token;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, NULL));
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  if (keep)
    *keep = batch;
  else
    mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  return result;
}

static mln_msg_wire_screen_point pixel_for(
  mln_map map, const mln_msg_map_view* view, mln_msg_wire_lat_lng coordinate
) {
  mln_msg_projected_point projected = {0};
  MLN_TEST_OK_MESSAGE(
    mln_test_project(
      map,
      (mln_msg_project_coordinates){
        .view = mln_test_saved_view(view),
        .coordinates =
          {&(mln_msg_wire_lat_lng){coordinate.latitude, coordinate.longitude},
           1}
      },
      &projected, MLN_TEST_DIAGNOSTIC
    ),
    mln_test_last_error()
  );
  return projected.point;
}

// Reads the latest frame back and returns the centroid of its red pixels in
// logical pixels from the top-left corner, measured at pixel centers.
static mln_msg_wire_screen_point drawn_dot(
  const mln_test_render_fixture* fixture, const char* label
) {
  static uint8_t pixels[side * side * 4];
  mln_msg_pixel_layout info = {0};
  MLN_TEST_OK(
    mln_test_render_read_back(fixture, &info, pixels, sizeof(pixels))
  );
  TEST_ASSERT_LESS_OR_EQUAL_UINT32(side, info.width);
  TEST_ASSERT_LESS_OR_EQUAL_UINT32(side, info.height);
  double x = 0.0;
  double y = 0.0;
  size_t count = 0;
  for (uint32_t row = 0; row < info.height; row += 1) {
    for (uint32_t column = 0; column < info.width; column += 1) {
      const uint8_t* pixel = pixels + (size_t)row * info.stride + column * 4U;
      if (pixel[0] >= 128 && pixel[1] < 64 && pixel[2] < 64) {
        x += column + 0.5;
        y += row + 0.5;
        count += 1;
      }
    }
  }
  TEST_ASSERT_GREATER_THAN_size_t_MESSAGE(0, count, label);
  return (mln_msg_wire_screen_point){
    .x = x / (double)count, .y = y / (double)count
  };
}

typedef struct view_row {
  const char* label;
  // The camera center's offset from the dot, in degrees.
  double latitude_offset;
  double longitude_offset;
  double zoom;
  double bearing;
  double pitch;
  double center_altitude;
  // The viewport's padding.
  mln_msg_edge_insets padding;
  // Whether the row sets `focus`, without which the center draws in the
  // middle of the visible area.
  bool focused;
  mln_msg_focus focus;
  uint32_t north_orientation;
  bool oblique;
  mln_msg_wire_screen_point height_offset;
  // Bounds that reach the other world copy the center is in.
  bool world_copy;
} view_row;

// Raises the zoom and pitch limits past the map's defaults of 22 and 60.
static void apply(mln_map map, const view_row* row) {
  const mln_msg_map_settings settings = {
    .max_zoom = {true, 25.0},
    .max_pitch =
      {true, {.kind = MLN_PITCH_LIMIT_FIXED, .data.fixed_value = 85}},
    .bearing_limit = {true, {.kind = MLN_BEARING_LIMIT_FREE}},
    .bounds =
      {true,
       {.kind = row->world_copy ? MLN_CAMERA_BOUNDS_BOUNDED
                                : MLN_CAMERA_BOUNDS_UNBOUNDED,
        .data.bounded_value = {{-80, -900}, {80, 900}}}},
    .padding = {true, row->padding},
    .north_orientation = {true, row->north_orientation},
    .camera_projection = {
      true,
      {.kind = row->oblique ? MLN_CAMERA_PROJECTION_OBLIQUE
                            : MLN_CAMERA_PROJECTION_PERSPECTIVE,
       .data.oblique_value = row->height_offset}
    },
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, settings, rpc.mailbox, 1, NULL)
  );
  mln_msg_camera_update update = {0};
  update.camera.center.present = true;
  update.camera.zoom.present = true;
  update.camera.bearing.present = true;
  update.camera.pitch.present = true;
  update.camera.center_altitude.present = true;
  update.camera.focus.present = true;
  update.camera.center.value = (mln_msg_wire_lat_lng){
    .latitude = dot.latitude + row->latitude_offset,
    .longitude = dot.longitude + row->longitude_offset,
  };
  update.camera.zoom.value = row->zoom;
  update.camera.bearing.value = row->bearing;
  update.camera.pitch.value = row->pitch;
  update.camera.center_altitude.value = row->center_altitude;
  update.camera.focus.value =
    row->focused ? row->focus : (mln_msg_focus){0.5, 0.5};
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
}

// The longitude that `pixels` span at `zoom`.
static double degrees(double pixels, double zoom) {
  return pixels * 360.0 / (512.0 * pow(2.0, zoom));
}

// Expects `view` to place the dot within a pixel of `drawn`, and inverse
// conversion to preserve the visible world copy.
static void expect_matches(
  mln_map map, const mln_msg_map_view* view, const view_row* row,
  mln_msg_wire_screen_point drawn
) {
  const mln_msg_wire_screen_point projected = pixel_for(map, view, dot);
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1.0, drawn.x, projected.x, row->label);
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(1.0, drawn.y, projected.y, row->label);
  if (!row->world_copy) return;
  const mln_msg_wire_lat_lng visible_dot = {
    .latitude = dot.latitude,
    .longitude = dot.longitude + 360.0 * round(row->longitude_offset / 360.0),
  };
  const mln_msg_wire_screen_point unwrapped_projected =
    pixel_for(map, view, visible_dot);
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    1.0, drawn.x, unwrapped_projected.x, row->label
  );
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    1.0, drawn.y, unwrapped_projected.y, row->label
  );
  mln_msg_wire_lat_lng unwrapped = {0};
  MLN_TEST_OK(mln_test_unproject(
    map,
    (mln_msg_unproject_pixels){
      .view = mln_test_saved_view(view),
      .points = {&(mln_msg_wire_screen_point){drawn.x, drawn.y}, 1},
      .wrapped = false
    },
    &unwrapped, NULL
  ));
  const double pixel = degrees(1.0, row->zoom);
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    pixel, visible_dot.longitude, unwrapped.longitude, row->label
  );
  TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
    pixel, dot.latitude, unwrapped.latitude, row->label
  );
}

static const view_row rows[] = {
  {.label = "a plain camera",
   .latitude_offset = 0.015,
   .longitude_offset = 0.02,
   .zoom = 9.0},
  {.label = "a pitch above the default maximum",
   .latitude_offset = 0.01,
   .zoom = 9.0,
   .bearing = 30.0,
   .pitch = 75.0},
  {.label = "a zoom above the default maximum",
   .latitude_offset = -2e-7,
   .longitude_offset = 4e-7,
   .zoom = 23.5},
  {.label = "padding",
   .latitude_offset = -0.02,
   .longitude_offset = 0.03,
   .zoom = 9.0,
   .padding = {.top = 20.0, .left = 12.0}},
  {.label = "an off-center focus",
   .latitude_offset = 0.01,
   .longitude_offset = -0.02,
   .zoom = 9.0,
   .pitch = 30.0,
   .focused = true,
   .focus = {.x = 0.3, .y = 0.7}},
  {.label = "north to the left",
   .latitude_offset = 0.012,
   .longitude_offset = -0.01,
   .zoom = 9.0,
   .north_orientation = MLN_VIEW_NORTH_LEFT},
  // With a negative center altitude, sea level sits above it so oblique
  // height_offset shifts the dot horizontally as well as vertically,
  // distinguishing it from perspective while keeping it inside the clip depth.
  {.label = "oblique camera projection",
   .latitude_offset = 0.01,
   .longitude_offset = -0.015,
   .zoom = 9.0,
   .pitch = 40.0,
   .center_altitude = -1500.0,
   .padding = {.top = 24.0, .left = 16.0},
   .oblique = true,
   .height_offset = {.x = -0.6, .y = -0.8}},
  {.label = "another world copy",
   .latitude_offset = -0.01,
   .longitude_offset = 360.015,
   .zoom = 9.0,
   .world_copy = true},
  {.label = "two worlds west",
   .latitude_offset = -0.01,
   .longitude_offset = -720.015,
   .zoom = 9.0,
   .world_copy = true},
  {.label = "two worlds east",
   .latitude_offset = -0.01,
   .longitude_offset = 720.015,
   .zoom = 9.0,
   .world_copy = true},
};

enum { row_count = sizeof(rows) / sizeof(rows[0]) };

static void a_frame_view_places_coordinates_where_the_frame_drew_them(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  prepare(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  mln_test_frame_batch* views[row_count];
  mln_msg_wire_screen_point drawn[row_count];
  for (size_t index = 0; index < row_count; index += 1) {
    const view_row* row = &rows[index];
    apply(map, row);
    mln_test_render_until_idle(runtime, map, &fixture);
    views[index] = draw(&fixture, index + 1);
    const mln_msg_frame_result frame = views[index]->results[0];
    drawn[index] = drawn_dot(&fixture, row->label);
    expect_matches(map, &frame.view.value, row, drawn[index]);
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, row->zoom, frame.view.value.camera.zoom, row->label
    );
    TEST_ASSERT_DOUBLE_WITHIN_MESSAGE(
      1e-9, row->pitch, frame.view.value.camera.pitch, row->label
    );
  }
  TEST_ASSERT_GREATER_THAN_DOUBLE(
    180.0, views[row_count - 1]->results[0].view.value.camera.center.longitude
  );

  mln_msg_frame_demand demand = {0};
  MLN_TEST_OK(mln_test_demand_frame(fixture.map, demand, NULL));
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(&fixture);
  const mln_msg_frame_result unchanged = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_NO_UPDATE, unchanged.disposition
  );
  TEST_ASSERT_FALSE(unchanged.view.present);

  const mln_logical_size resized = {.width = 48, .height = 32};
  MLN_TEST_OK(mln_test_render_resize(
    &fixture, mln_test_render_extent(fixture.map, resized)
  ));
  const mln_msg_map_settings bounds = {
    .max_zoom = {true, 12.0},
    .bounds = {
      true,
      {.kind = MLN_CAMERA_BOUNDS_BOUNDED,
       .data.bounded_value = {{-60, -100}, {-50, -90}}}
    },
  };
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, bounds, rpc.mailbox, 1, NULL)
  );
  const mln_msg_frame_result later = render_frame(&fixture, 100);
  TEST_ASSERT_EQUAL_UINT32(48, later.view.value.extent.width);
  TEST_ASSERT_EQUAL_UINT32(32, later.view.value.extent.height);
  for (size_t index = 0; index < row_count; index += 1) {
    expect_matches(
      map, &views[index]->results[0].view.value, &rows[index], drawn[index]
    );
    mln_test_free_frames(views[index]);
  }

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void each_frame_of_a_transition_reports_its_own_view(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  prepare(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  apply(map, &rows[0]);
  mln_test_render_until_idle(runtime, map, &fixture);

  mln_msg_camera_update update = {0};
  update.mode = MLN_CAMERA_MODE_EASE;
  update.camera.center.present = true;
  update.camera.center.value = (mln_msg_wire_lat_lng){
    .latitude = dot.latitude - 0.015, .longitude = dot.longitude - 0.02
  };
  // Far longer than the case, so that every frame below lands mid-pan.
  update.animation.duration_ms.present = true;
  update.animation.easing.present = true;
  update.animation.duration_ms.value = 600000;
  update.animation.easing.value = (mln_msg_unit_bezier){0.0, 0.0, 1.0, 1.0};
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  mln_msg_camera previous = {0};
  size_t distinct_views = 0;
  const mln_test_deadline deadline = mln_test_deadline_default();
  for (uint64_t token = 1;
       distinct_views < 3 && !mln_test_deadline_passed(deadline); token += 1) {
    mln_test_frame_batch* held;
    const mln_msg_frame_result frame = render_update(&fixture, token, &held);
    expect_matches(
      map, &frame.view.value, &rows[0], drawn_dot(&fixture, rows[0].label)
    );
    if (
      frame.view.value.camera.center.latitude != previous.center.latitude ||
      frame.view.value.camera.center.longitude != previous.center.longitude
    ) {
      distinct_views += 1;
    }
    previous = frame.view.value.camera;
    mln_test_free_frames(held);
  }
  TEST_ASSERT_EQUAL_size_t(3, distinct_views);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Requests render-if-needed demands that wait for a map update until one
// renders an update at or past `generation`, as a host gates presentation on a
// command, and returns that frame.
static mln_msg_frame_result render_through_update(
  const mln_test_render_fixture* fixture, uint64_t generation
) {
  const mln_test_deadline deadline = mln_test_deadline_default();
  for (uint64_t token = 1; !mln_test_deadline_passed(deadline); token += 1) {
    const mln_msg_frame_result result = render_update(fixture, token, NULL);
    if (result.map_update_generation >= generation) return result;
  }
  TEST_FAIL_MESSAGE("no frame rendered the command's render update");
  return (mln_msg_frame_result){0};
}

static void a_frame_at_a_commands_render_update_draws_the_command(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  const mln_msg_frame_result before = render_frame(&fixture, 1);

  mln_msg_camera_update update = {0};
  update.camera.center.present = true;
  update.camera.zoom.present = true;
  update.camera.center.value.latitude = -21.0;
  update.camera.center.value.longitude = 43.0;
  update.camera.zoom.value = 2.0;
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  mln_test_rpc_wait(&rpc);
  MLN_TEST_OK(rpc.reply.status);
  const uint64_t render_update = rpc.reply.render_update_generation;
  mln_test_rpc_close(&rpc);
  TEST_ASSERT_GREATER_THAN_UINT64(before.map_update_generation, render_update);

  const mln_msg_frame_result frame =
    render_through_update(&fixture, render_update);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, -21.0, frame.view.value.camera.center.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, 43.0, frame.view.value.camera.center.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 2.0, frame.view.value.camera.zoom);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_session_resize_reports_the_render_update_of_its_extent(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  render_frame(&fixture, 1);

  const mln_logical_size resized = {.width = 48, .height = 32};
  mln_test_rpc resize = mln_test_rpc_open();
  MLN_TEST_OK(mln_test_resize(
    fixture.map, mln_test_render_extent(fixture.map, resized), &resize
  ));
  MLN_TEST_OK(mln_test_render_rpc_wait(&fixture, &resize));
  const uint64_t render_update = resize.reply.render_update_generation;
  mln_test_rpc_close(&resize);

  const mln_msg_frame_result frame =
    render_through_update(&fixture, render_update);
  TEST_ASSERT_EQUAL_UINT32(48, frame.view.value.extent.width);
  TEST_ASSERT_EQUAL_UINT32(32, frame.view.value.extent.height);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(a_frame_view_places_coordinates_where_the_frame_drew_them);
  RUN_TEST(each_frame_of_a_transition_reports_its_own_view);
  RUN_TEST(a_frame_at_a_commands_render_update_draws_the_command);
  RUN_TEST(a_session_resize_reports_the_render_update_of_its_extent);
}
