// Standalone view converters and their coordinate, camera and terrain queries.

#include <math.h>
#include <string.h>

#include "support/test_support.h"

static void set_projection_name(char dst[MLN_PROJECTION_NAME_CAPACITY], const char* name) {
  memset(dst, 0, MLN_PROJECTION_NAME_CAPACITY);
  const size_t len = strlen(name);
  TEST_ASSERT_LESS_THAN_size_t(MLN_PROJECTION_NAME_CAPACITY, len);
  memcpy(dst, name, len);
}

static mln_camera read_camera(mln_view_converter converter) {
  mln_view_converter_camera_result result = {
    .size = sizeof(mln_view_converter_camera_result)
  };
  MLN_TEST_OK(mln_view_converter_get_camera(converter, &result, NULL));
  return result.camera;
}

static void converter_outlives_its_source_map_and_runtime(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  const mln_view_converter converter = mln_test_map_create_view_converter(map);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  const mln_camera source_camera = read_camera(converter);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 0.0, source_camera.center.latitude);

  mln_handle_dispose(converter, NULL);

  mln_handle_dispose(converter, NULL);
  mln_view_converter_camera_result camera = {
    .size = sizeof(mln_view_converter_camera_result)
  };
  MLN_TEST_INVALID_STATE(
    mln_view_converter_get_camera(converter, &camera, NULL)
  );
  mln_camera_options zoom = {.size = sizeof(mln_camera_options)};
  zoom.fields = MLN_CAMERA_OPTION_ZOOM;
  zoom.zoom = 2.0;
  MLN_TEST_INVALID_STATE(
    mln_view_converter_set_camera(converter, &zoom, NULL)
  );
  mln_screen_point point = {0};
  const mln_lat_lng coordinate = {.latitude = 0.0, .longitude = 0.0};
  MLN_TEST_INVALID_STATE(mln_view_converter_pixels_for_lat_lngs(
    converter, &coordinate, 1, &point, NULL
  ));
  mln_lat_lng converted = {0};
  MLN_TEST_INVALID_STATE(mln_view_converter_lat_lngs_for_pixels(
    converter, &point, 1, true, &converted, NULL
  ));
  MLN_TEST_INVALID_STATE(mln_view_converter_lat_lngs_for_pixels(
    converter, &point, 1, false, &converted, NULL
  ));
}

static mln_screen_point projected_pixel(
  mln_view_converter converter, mln_lat_lng coordinate
) {
  mln_screen_point point = {0};
  MLN_TEST_OK(mln_view_converter_pixels_for_lat_lngs(
    converter, &coordinate, 1, &point, NULL
  ));
  return point;
}

// A converter without a view converts for the map's current view, as one of
// its snapshot's view does. Without terrain it has no ground to read. It
// outlives the map, which it needs to be created.
static void a_converter_without_a_view_converts_for_the_maps_view(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_camera_update pitched = {
    .size = sizeof(mln_camera_update),
    .camera = {.size = sizeof(mln_camera_options)}
  };
  pitched.mode = MLN_CAMERA_UPDATE_MODE_JUMP;
  pitched.camera.fields = MLN_CAMERA_OPTION_ZOOM | MLN_CAMERA_OPTION_PITCH;
  pitched.camera.zoom = 4.0;
  pitched.camera.pitch = 50.0;
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &pitched, &completion.descriptor, NULL)
  );

  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));
  mln_view_converter converter = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_view_converter_create(map, NULL, &converter, NULL));
  mln_view_converter from_view = MLN_HANDLE_NULL;
  MLN_TEST_OK(
    mln_view_converter_create(map, &snapshot.view, &from_view, NULL)
  );
  mln_test_destroy_map(map);
  mln_view_converter rejected = MLN_HANDLE_NULL;
  MLN_TEST_INVALID_STATE(
    mln_view_converter_create(map, NULL, &rejected, NULL)
  );
  MLN_TEST_INVALID_STATE(
    mln_view_converter_create(map, &snapshot.view, &rejected, NULL)
  );
  TEST_ASSERT_EQUAL_UINT64(MLN_HANDLE_NULL, rejected);
  mln_test_destroy_runtime(runtime);

  const mln_lat_lng coordinates[] = {
    {.latitude = 0.0, .longitude = 0.0},
    {.latitude = 10.0, .longitude = 20.0},
    {.latitude = -5.0, .longitude = -8.0},
  };
  for (size_t index = 0; index < 3; index += 1) {
    const mln_screen_point expected =
      projected_pixel(from_view, coordinates[index]);
    const mln_screen_point actual =
      projected_pixel(converter, coordinates[index]);
    TEST_ASSERT_DOUBLE_WITHIN(1e-9, expected.x, actual.x);
    TEST_ASSERT_DOUBLE_WITHIN(1e-9, expected.y, actual.y);
  }

  const mln_lat_lng origin = {.latitude = 0.0, .longitude = 0.0};
  mln_view_location_info info = {
    .size = sizeof(mln_view_location_info),
    .fields = MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION,
  };
  MLN_TEST_OK(mln_view_converter_get_location_info(
    converter, &origin, MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION, &info, NULL
  ));
  TEST_ASSERT_EQUAL_UINT32(0, info.fields);
  mln_view_location_info undersized = {
    .size = sizeof(mln_view_location_info) - 1,
    .fields = MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION,
  };
  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    converter, &origin, MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION, &undersized,
    NULL
  ));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION, undersized.fields
  );
  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    converter, &origin, MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION, NULL, NULL
  ));

  mln_handle_dispose(converter, NULL);
  mln_handle_dispose(from_view, NULL);
  MLN_TEST_INVALID_STATE(mln_view_converter_get_location_info(
    converter, &origin, MLN_VIEW_LOCATION_INFO_TERRAIN_ELEVATION, &info, NULL
  ));
}

static void converter_follows_committed_extent_viewport_and_camera_projection(
  void
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_map_snapshot initial = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &initial, NULL));
  const mln_view_converter before = mln_test_map_create_view_converter(map);

  MLN_TEST_AWAIT_OK(mln_map_resize(
    map, (mln_logical_extent){512, 256, 1.0}, &completion.descriptor, NULL
  ));
  mln_camera_update padded = {
    .size = sizeof(mln_camera_update),
    .camera = {.size = sizeof(mln_camera_options)}
  };
  padded.mode = MLN_CAMERA_UPDATE_MODE_JUMP;
  padded.camera = (mln_camera_options){.size = sizeof(mln_camera_options)};
  padded.camera.fields = MLN_CAMERA_OPTION_PADDING;
  padded.camera.padding = (mln_edge_insets){.top = 40.0, .left = 100.0};
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &padded, &completion.descriptor, NULL)
  );
  mln_map_options viewport = {.size = sizeof(mln_map_options)};
  viewport.fields =
    MLN_MAP_OPTION_NORTH_ORIENTATION | MLN_MAP_OPTION_CAMERA_PROJECTION;
  viewport.north_orientation = MLN_NORTH_ORIENTATION_RIGHT;
  viewport.camera_projection = (mln_camera_projection){
    .kind = MLN_CAMERA_PROJECTION_KIND_OBLIQUE,
    .data.oblique = {.height_offset = {.x = 0.0, .y = -1.0}},
  };
  MLN_TEST_AWAIT_OK(
    mln_map_set_options(map, &viewport, &completion.descriptor, NULL)
  );

  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_CAMERA_PROJECTION_KIND_OBLIQUE,
    snapshot.view.viewport.camera_projection.kind
  );
  mln_view_converter converter = MLN_HANDLE_NULL;
  MLN_TEST_OK(
    mln_view_converter_create(map, &snapshot.view, &converter, NULL)
  );

  // The converter rebuilds its transform from the view's degrees and meters,
  // so its camera agrees with the view within a tolerance rather than bytewise.
  const mln_camera camera = read_camera(converter);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, snapshot.view.camera.center.latitude, camera.center.latitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-9, snapshot.view.camera.center.longitude, camera.center.longitude
  );
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, snapshot.view.camera.zoom, camera.zoom);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, snapshot.view.camera.bearing, camera.bearing);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, snapshot.view.camera.pitch, camera.pitch);

  const mln_lat_lng center = snapshot.view.camera.center;
  // Perspective mode draws the center at the middle of the padded area, at
  // (306, 148). Oblique mode ignores padding, so the center stays at the
  // middle of the extent only when the converter copied that camera projection.
  const mln_screen_point centered = projected_pixel(converter, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 256.0, centered.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 128.0, centered.y);
  // North points right, so a coordinate north of the center lies to its right.
  const mln_screen_point northward = projected_pixel(
    converter,
    (mln_lat_lng){
      .latitude = center.latitude + 10.0, .longitude = center.longitude
    }
  );
  TEST_ASSERT_GREATER_THAN_DOUBLE(centered.x + 1.0, northward.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, centered.y, northward.y);

  const mln_screen_point earlier = projected_pixel(before, center);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, initial.view.extent.width / 2.0, earlier.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, initial.view.extent.height / 2.0, earlier.y);

  mln_handle_dispose(converter, NULL);
  mln_handle_dispose(before, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct converter_call {
  mln_map map;
  mln_map_view view;
  bool null_view;
  bool null_output;
  mln_view_converter preset;
} converter_call;

static void null_map(void* call) {
  ((converter_call*)call)->map = MLN_HANDLE_NULL;
}
static void null_view(void* call) {
  ((converter_call*)call)->null_view = true;
}
static void undersized(void* call) {
  ((converter_call*)call)->view.size = sizeof(mln_map_view) - 1;
}
static void latitude_past_the_pole(void* call) {
  ((converter_call*)call)->view.camera.center.latitude = 90.5;
}
static void negative_padding(void* call) {
  ((converter_call*)call)->view.camera.padding.left = -1.0;
}
static void nan_bearing(void* call) {
  ((converter_call*)call)->view.camera.bearing = NAN;
}
static void zoom_past_the_limit(void* call) {
  ((converter_call*)call)->view.camera.zoom = 26.0;
}
static void zero_width(void* call) {
  ((converter_call*)call)->view.extent.width = 0;
}
static void zero_scale_factor(void* call) {
  ((converter_call*)call)->view.extent.scale_factor = 0.0;
}
static void infinite_oblique_offset(void* call) {
  ((converter_call*)call)->view.viewport.camera_projection =
    (mln_camera_projection){
      .kind = MLN_CAMERA_PROJECTION_KIND_OBLIQUE,
      .data.oblique = {.height_offset = {.x = INFINITY, .y = 0.0}},
    };
}
static void unknown_camera_projection(void* call) {
  ((converter_call*)call)->view.viewport.camera_projection.kind = 9;
}
static void negative_frustum_offset(void* call) {
  ((converter_call*)call)->view.viewport.frustum_offset.top = -1.0;
}
static void unknown_orientation(void* call) {
  ((converter_call*)call)->view.viewport.north_orientation = 9;
}
static void unknown_projection_name(void* call) {
  set_projection_name(
    ((converter_call*)call)->view.projection.to, "test:unregistered"
  );
}
static void unterminated_projection_name(void* call) {
  memset(
    ((converter_call*)call)->view.projection.from, 'a',
    MLN_PROJECTION_NAME_CAPACITY
  );
}
static void nan_projection_transition(void* call) {
  converter_call* conv = call;
  set_projection_name(conv->view.projection.to, "vertical-perspective");
  conv->view.projection.transition = NAN;
}
static void halfway_to_the_globe(void* call) {
  converter_call* conv = call;
  set_projection_name(conv->view.projection.to, "vertical-perspective");
  conv->view.projection.transition = 0.5;
}
static void globe_projection(void* call) {
  converter_call* conv = call;
  set_projection_name(conv->view.projection.from, "globe");
  set_projection_name(conv->view.projection.to, "globe");
}
static void done_leaving_the_globe(void* call) {
  converter_call* conv = call;
  set_projection_name(conv->view.projection.from, "globe");
  conv->view.projection.transition = 1.0;
}
static void zeroed_projection(void* call) {
  converter_call* conv = call;
  conv->view.projection = (mln_projection_definition){0};
}
static void null_output(void* call) {
  ((converter_call*)call)->null_output = true;
}
static void occupied_output(void* call) {
  ((converter_call*)call)->preset = 1;
}

static mln_status submit_converter(
  void* context, const void* descriptor, mln_diagnostic* diagnostic
) {
  (void)context;
  const converter_call* call = descriptor;
  mln_view_converter converter = call->preset;
  const mln_status status = mln_view_converter_create(
    call->map, call->null_view ? NULL : &call->view,
    call->null_output ? NULL : &converter, diagnostic
  );
  if (status == MLN_STATUS_OK) {
    mln_handle_dispose(converter, NULL);
  } else {
    TEST_ASSERT_EQUAL_UINT64(call->preset, converter);
  }
  return status;
}

static void creation_rejects_invalid_views(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));
  const converter_call defaults = {.map = map, .view = snapshot.view};

  static const mln_test_validation_case cases[] = {
    {"a snapshot's view", NULL, MLN_STATUS_OK, NULL},
    {"the map's view", null_view, MLN_STATUS_OK, NULL},
    {"null map", null_map, MLN_STATUS_INVALID_ARGUMENT, "must not be null"},
    {"undersized view", undersized, MLN_STATUS_INVALID_ARGUMENT, "size"},
    {"latitude past the pole", latitude_past_the_pole,
     MLN_STATUS_INVALID_ARGUMENT, "within [-90, 90]"},
    {"negative padding", negative_padding, MLN_STATUS_INVALID_ARGUMENT,
     "padding"},
    {"non-finite bearing", nan_bearing, MLN_STATUS_INVALID_ARGUMENT, "finite"},
    {"zoom past the limit", zoom_past_the_limit, MLN_STATUS_INVALID_ARGUMENT,
     "limits"},
    {"zero width", zero_width, MLN_STATUS_INVALID_ARGUMENT, "extent"},
    {"zero scale factor", zero_scale_factor, MLN_STATUS_INVALID_ARGUMENT,
     "extent"},
    {"infinite oblique offset", infinite_oblique_offset,
     MLN_STATUS_INVALID_ARGUMENT, "height_offset"},
    {"unknown camera projection", unknown_camera_projection,
     MLN_STATUS_INVALID_ARGUMENT, "camera_projection"},
    {"negative frustum offset", negative_frustum_offset,
     MLN_STATUS_INVALID_ARGUMENT, "frustum offset"},
    {"unknown orientation", unknown_orientation, MLN_STATUS_INVALID_ARGUMENT,
     "north_orientation"},
    {"unknown projection name", unknown_projection_name,
     MLN_STATUS_INVALID_ARGUMENT, "isn't registered"},
    {"unterminated projection name", unterminated_projection_name,
     MLN_STATUS_INVALID_ARGUMENT, "NUL-terminated"},
    {"non-finite projection transition", nan_projection_transition,
     MLN_STATUS_INVALID_ARGUMENT, "projection transition"},
    {"done leaving the globe", done_leaving_the_globe, MLN_STATUS_OK, NULL},
    {"zeroed projection", zeroed_projection, MLN_STATUS_OK, NULL},
    {"null output", null_output, MLN_STATUS_INVALID_ARGUMENT, "out_converter"},
    {"occupied output", occupied_output, MLN_STATUS_INVALID_ARGUMENT,
     "out_converter"},
  };
  mln_test_run_validation_table(
    cases, sizeof(cases) / sizeof(cases[0]), &defaults, sizeof(defaults),
    submit_converter, NULL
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
  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));

  static const struct {
    const char* label;
    void (*mutate)(void* call);
  } views[] = {
    {"halfway to the globe", halfway_to_the_globe},
    {"globe projection", globe_projection},
  };
  for (size_t index = 0; index < sizeof(views) / sizeof(views[0]); index += 1) {
    converter_call call = {.view = snapshot.view};
    call.view.camera.center = (mln_lat_lng){0.0, 0.0};
    views[index].mutate(&call);
    mln_view_converter converter = MLN_HANDLE_NULL;
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      MLN_STATUS_OK,
      mln_view_converter_create(map, &call.view, &converter, NULL),
      views[index].label
    );
    const mln_lat_lng near_side = {0.0, 0.0};
    const mln_lat_lng far_side = {0.0, 180.0};
    mln_view_location_info info = {
      .size = sizeof(mln_view_location_info),
      .occluded = true,
    };
    MLN_TEST_OK(mln_view_converter_get_location_info(
      converter, &near_side, MLN_VIEW_LOCATION_INFO_OCCLUDED, &info, NULL
    ));
    TEST_ASSERT_EQUAL_UINT32(MLN_VIEW_LOCATION_INFO_OCCLUDED, info.fields);
    TEST_ASSERT_FALSE_MESSAGE(info.occluded, views[index].label);
    MLN_TEST_OK(mln_view_converter_get_location_info(
      converter, &far_side, MLN_VIEW_LOCATION_INFO_OCCLUDED, &info, NULL
    ));
    TEST_ASSERT_EQUAL_UINT32(MLN_VIEW_LOCATION_INFO_OCCLUDED, info.fields);
    TEST_ASSERT_TRUE_MESSAGE(info.occluded, views[index].label);
    mln_handle_dispose(converter, NULL);
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A Mercator view hides no location.
static void a_mercator_view_hides_no_location(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_FALSE(snapshot.globe_rendering);
  TEST_ASSERT_EQUAL_STRING("mercator", snapshot.view.projection.from);
  TEST_ASSERT_EQUAL_STRING("mercator", snapshot.view.projection.to);

  mln_view_converter converter = MLN_HANDLE_NULL;
  MLN_TEST_OK(
    mln_view_converter_create(map, &snapshot.view, &converter, NULL)
  );
  const mln_lat_lng locations[] = {{0.0, 0.0}, {0.0, 180.0}, {-80.0, 90.0}};
  for (size_t index = 0; index < sizeof(locations) / sizeof(locations[0]);
       index += 1) {
    mln_view_location_info info = {
      .size = sizeof(mln_view_location_info),
      .occluded = true,
    };
    MLN_TEST_OK(mln_view_converter_get_location_info(
      converter, &locations[index], MLN_VIEW_LOCATION_INFO_OCCLUDED, &info, NULL
    ));
    TEST_ASSERT_EQUAL_UINT32(MLN_VIEW_LOCATION_INFO_OCCLUDED, info.fields);
    TEST_ASSERT_FALSE(info.occluded);
  }

  const mln_lat_lng invalid_coord = {91.0, 0.0};
  const mln_lat_lng origin = {0.0, 0.0};
  mln_view_location_info unchanged = {
    .size = sizeof(mln_view_location_info),
    .occluded = true,
  };
  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    converter, &invalid_coord, MLN_VIEW_LOCATION_INFO_OCCLUDED, &unchanged, NULL
  ));
  TEST_ASSERT_TRUE(unchanged.occluded);
  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    converter, &origin, MLN_VIEW_LOCATION_INFO_OCCLUDED, NULL, NULL
  ));
  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    MLN_HANDLE_NULL, &origin, MLN_VIEW_LOCATION_INFO_OCCLUDED, &unchanged, NULL
  ));
  TEST_ASSERT_TRUE(unchanged.occluded);

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_view_converter_ignores_the_maps_constraints(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_map_options bounds = {.size = sizeof(mln_map_options)};
  bounds.fields = MLN_MAP_OPTION_MAX_ZOOM | MLN_MAP_OPTION_MAX_PITCH;
  bounds.max_zoom = 4.0;
  bounds.max_pitch = (mln_pitch_limit){
    .kind = MLN_PITCH_LIMIT_KIND_FIXED,
    .data.fixed = 10.0,
  };
  MLN_TEST_AWAIT_OK(
    mln_map_set_options(map, &bounds, &completion.descriptor, NULL)
  );
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  mln_camera_options camera = {.size = sizeof(mln_camera_options)};
  camera.fields = MLN_CAMERA_OPTION_ZOOM | MLN_CAMERA_OPTION_PITCH;
  camera.zoom = 24.0;
  camera.pitch = 70.0;
  MLN_TEST_OK(mln_view_converter_set_camera(converter, &camera, NULL));
  const mln_camera applied = read_camera(converter);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 24.0, applied.zoom);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 70.0, applied.pitch);

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void setters_apply_before_return(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  // A camera passed by pointer versions itself, unlike one embedded in an
  // update.
  mln_view_converter_camera_result too_small_result = {
    .size = sizeof(mln_view_converter_camera_result) - 1
  };
  MLN_TEST_INVALID(
    mln_view_converter_get_camera(converter, &too_small_result, NULL)
  );
  MLN_TEST_INVALID(mln_view_converter_get_camera(converter, NULL, NULL));
  mln_camera_options too_small = {.size = sizeof(mln_camera_options) - 1};
  MLN_TEST_INVALID(mln_view_converter_set_camera(converter, &too_small, NULL));

  mln_camera_options camera = {.size = sizeof(mln_camera_options)};
  camera.fields = MLN_CAMERA_OPTION_CENTER | MLN_CAMERA_OPTION_ZOOM;
  camera.center.latitude = 20.0;
  camera.center.longitude = 40.0;
  camera.zoom = 6.0;
  MLN_TEST_OK(mln_view_converter_set_camera(converter, &camera, NULL));
  const mln_camera committed = read_camera(converter);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 20.0, committed.center.latitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 40.0, committed.center.longitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 6.0, committed.zoom);

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static mln_lat_lng coordinate_for_pixel(
  mln_view_converter converter, mln_screen_point point, bool unwrapped
) {
  mln_lat_lng coordinate = {0};
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_pixels(
    converter, &point, 1, !unwrapped, &coordinate, NULL
  ));
  return coordinate;
}

// Converts a batch and checks that each element agrees with the single call.
static void coordinates_for_pixels(
  mln_view_converter converter, const mln_screen_point* points, size_t count,
  bool unwrapped, mln_lat_lng* out_coordinates
) {
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_pixels(
    converter, points, count, !unwrapped, out_coordinates, NULL
  ));
  for (size_t index = 0; index < count; ++index) {
    const mln_lat_lng single =
      coordinate_for_pixel(converter, points[index], unwrapped);
    TEST_ASSERT_EQUAL_DOUBLE(single.latitude, out_coordinates[index].latitude);
    TEST_ASSERT_EQUAL_DOUBLE(
      single.longitude, out_coordinates[index].longitude
    );
  }
}

static void jump_to(mln_map map, double longitude, double zoom) {
  mln_camera_update update = {
    .size = sizeof(mln_camera_update),
    .camera = {.size = sizeof(mln_camera_options)}
  };
  update.camera.fields = MLN_CAMERA_OPTION_CENTER | MLN_CAMERA_OPTION_ZOOM;
  update.camera.center.latitude = 0.0;
  update.camera.center.longitude = longitude;
  update.camera.zoom = zoom;
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &update, &completion.descriptor, NULL)
  );
}

static void unwrapped_conversion_preserves_world_copies(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map_create_options options = mln_test_map_options();
  options.initial_extent.width = 1024;
  options.initial_extent.height = 512;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  jump_to(map, 179.0, 0.0);
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  // At zoom 0 the world is 512 pixels wide, so the viewport shows two copies.
  const mln_screen_point points[] = {
    {.x = 0.0, .y = 256.0},
    {.x = 512.0, .y = 256.0},
    {.x = 1024.0, .y = 256.0},
  };
  mln_lat_lng wrapped[3] = {0};
  mln_lat_lng unwrapped[3] = {0};
  coordinates_for_pixels(converter, points, 3, false, wrapped);
  coordinates_for_pixels(converter, points, 3, true, unwrapped);
  for (size_t index = 0; index < 3; index++) {
    TEST_ASSERT_TRUE(wrapped[index].longitude >= -180.0);
    TEST_ASSERT_TRUE(wrapped[index].longitude <= 180.0);
  }
  TEST_ASSERT_DOUBLE_WITHIN(1e-10, 179.0, unwrapped[1].longitude);
  TEST_ASSERT_TRUE(unwrapped[2].longitude - unwrapped[0].longitude > 360.0);

  const mln_lat_lng wrapped_right =
    coordinate_for_pixel(converter, points[2], false);
  TEST_ASSERT_TRUE(wrapped_right.longitude >= -180.0);
  TEST_ASSERT_TRUE(wrapped_right.longitude <= 180.0);
  const mln_lat_lng unwrapped_right =
    coordinate_for_pixel(converter, points[2], true);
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
  mln_handle_dispose(converter, NULL);
  converter = mln_test_map_create_view_converter(map);
  const mln_screen_point edges[] = {points[0], points[2]};
  mln_lat_lng edges_wrapped[2] = {0};
  mln_lat_lng edges_unwrapped[2] = {0};
  coordinates_for_pixels(converter, edges, 2, false, edges_wrapped);
  coordinates_for_pixels(converter, edges, 2, true, edges_unwrapped);
  TEST_ASSERT_TRUE(edges_unwrapped[0].longitude < edges_unwrapped[1].longitude);
  TEST_ASSERT_TRUE(edges_unwrapped[0].longitude < 180.0);
  TEST_ASSERT_TRUE(edges_unwrapped[1].longitude > 180.0);
  TEST_ASSERT_TRUE(
    edges_unwrapped[1].longitude - edges_unwrapped[0].longitude < 360.0
  );
  TEST_ASSERT_TRUE(edges_wrapped[0].longitude > 0.0);
  TEST_ASSERT_TRUE(edges_wrapped[1].longitude < 0.0);

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static double converter_meters_per_pixel(
  mln_view_converter converter, double latitude
) {
  const mln_lat_lng coordinate = {.latitude = latitude, .longitude = 0.0};
  mln_view_location_info info = {.size = sizeof(mln_view_location_info)};
  MLN_TEST_OK(mln_view_converter_get_location_info(
    converter, &coordinate, MLN_VIEW_LOCATION_INFO_METERS_PER_PIXEL, &info, NULL
  ));
  TEST_ASSERT_EQUAL_UINT32(MLN_VIEW_LOCATION_INFO_METERS_PER_PIXEL, info.fields);
  return info.meters_per_pixel;
}

static double snapshot_meters_per_pixel(mln_map map, double latitude) {
  mln_view_converter converter = mln_test_map_create_view_converter(map);
  double meters = converter_meters_per_pixel(converter, latitude);
  mln_handle_dispose(converter, NULL);
  return meters;
}

static void meters_per_pixel_follows_the_converter_camera(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_camera_update update = {
    .size = sizeof(mln_camera_update),
    .camera = {.size = sizeof(mln_camera_options)}
  };
  update.camera.fields = MLN_CAMERA_OPTION_ZOOM;
  update.camera.zoom = 3.0;
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &update, &completion.descriptor, NULL)
  );
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  const double at_creation = snapshot_meters_per_pixel(map, 45.0);
  TEST_ASSERT_EQUAL_DOUBLE(
    at_creation, converter_meters_per_pixel(converter, 45.0)
  );
  TEST_ASSERT_GREATER_THAN_DOUBLE(
    at_creation, converter_meters_per_pixel(converter, 0.0)
  );

  update.camera.zoom = 4.0;
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &update, &completion.descriptor, NULL)
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    at_creation * 1e-9, at_creation / 2.0, snapshot_meters_per_pixel(map, 45.0)
  );
  TEST_ASSERT_EQUAL_DOUBLE(
    at_creation, converter_meters_per_pixel(converter, 45.0)
  );

  mln_camera_options camera = {.size = sizeof(mln_camera_options)};
  camera.fields = MLN_CAMERA_OPTION_ZOOM;
  camera.zoom = 4.0;
  MLN_TEST_OK(mln_view_converter_set_camera(converter, &camera, NULL));
  TEST_ASSERT_DOUBLE_WITHIN(
    at_creation * 1e-9, at_creation / 2.0,
    converter_meters_per_pixel(converter, 45.0)
  );

  mln_view_location_info untouched = {
    .size = sizeof(mln_view_location_info),
    .meters_per_pixel = -1.0,
  };
  const mln_lat_lng invalid[] = {
    {.latitude = 90.5, .longitude = 0.0},
    {.latitude = NAN, .longitude = 0.0},
    {.latitude = 0.0, .longitude = NAN},
  };
  for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); i++) {
    MLN_TEST_INVALID(mln_view_converter_get_location_info(
      converter, &invalid[i], MLN_VIEW_LOCATION_INFO_METERS_PER_PIXEL,
      &untouched, NULL
    ));
  }
  TEST_ASSERT_EQUAL_DOUBLE(-1.0, untouched.meters_per_pixel);
  const mln_lat_lng origin = {0};
  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    converter, &origin, MLN_VIEW_LOCATION_INFO_METERS_PER_PIXEL, NULL, NULL
  ));

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct converter_thread_probe {
  mln_view_converter converter;
  mln_status set_camera_status;
  mln_status get_camera_status;
  double observed_zoom;
  mln_status pixel_status;
  mln_status coordinate_status;
  double round_trip_latitude;
} converter_thread_probe;

static void converter_foreign_thread(void* argument) {
  converter_thread_probe* probe = argument;
  mln_camera_options camera = {.size = sizeof(mln_camera_options)};
  camera.fields = MLN_CAMERA_OPTION_CENTER | MLN_CAMERA_OPTION_ZOOM;
  camera.center.latitude = 15.0;
  camera.center.longitude = 25.0;
  camera.zoom = 3.0;
  probe->set_camera_status =
    mln_view_converter_set_camera(probe->converter, &camera, NULL);

  mln_view_converter_camera_result observed = {
    .size = sizeof(mln_view_converter_camera_result)
  };
  probe->get_camera_status =
    mln_view_converter_get_camera(probe->converter, &observed, NULL);
  probe->observed_zoom = observed.camera.zoom;

  mln_screen_point pixel = {0};
  probe->pixel_status = mln_view_converter_pixels_for_lat_lngs(
    probe->converter, &(mln_lat_lng){.latitude = 15.0, .longitude = 25.0}, 1,
    &pixel, NULL
  );
  mln_lat_lng coordinate = {0};
  probe->coordinate_status = mln_view_converter_lat_lngs_for_pixels(
    probe->converter, &pixel, 1, true, &coordinate, NULL
  );
  probe->round_trip_latitude = coordinate.latitude;

  mln_handle_dispose(probe->converter, NULL);
}

static void converter_handles_are_callable_from_foreign_threads(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  converter_thread_probe probe = {
    .converter = mln_test_map_create_view_converter(map),
    .set_camera_status = MLN_STATUS_INVALID_STATE,
    .get_camera_status = MLN_STATUS_INVALID_STATE,
    .observed_zoom = 0.0,
    .pixel_status = MLN_STATUS_INVALID_STATE,
    .coordinate_status = MLN_STATUS_INVALID_STATE,
    .round_trip_latitude = 0.0,
  };
  mln_test_thread* thread =
    mln_test_thread_start(converter_foreign_thread, &probe);
  mln_test_thread_join(thread);

  MLN_TEST_OK(probe.set_camera_status);
  MLN_TEST_OK(probe.get_camera_status);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 3.0, probe.observed_zoom);
  MLN_TEST_OK(probe.pixel_status);
  MLN_TEST_OK(probe.coordinate_status);
  TEST_ASSERT_DOUBLE_WITHIN(1e-7, 15.0, probe.round_trip_latitude);
  mln_view_converter_camera_result camera = {
    .size = sizeof(mln_view_converter_camera_result)
  };
  MLN_TEST_INVALID_STATE(
    mln_view_converter_get_camera(probe.converter, &camera, NULL)
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void converter_setters_reject_invalid_values(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_converter converter = mln_test_map_create_view_converter(map);
  const mln_camera before = read_camera(converter);

  mln_camera_options camera = {.size = sizeof(mln_camera_options)};
  camera.fields = MLN_CAMERA_OPTION_ZOOM;
  camera.zoom = NAN;
  MLN_TEST_INVALID(
    mln_view_converter_set_camera(converter, &camera, MLN_TEST_DIAGNOSTIC)
  );
  const mln_camera after = read_camera(converter);
  TEST_ASSERT_EQUAL_DOUBLE(before.center.latitude, after.center.latitude);
  TEST_ASSERT_EQUAL_DOUBLE(before.center.longitude, after.center.longitude);
  TEST_ASSERT_EQUAL_DOUBLE(before.zoom, after.zoom);
  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void conversions_reject_invalid_inputs_without_writing_outputs(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_converter converter = mln_test_map_create_view_converter(map);
  const mln_lat_lng coordinates[] = {{0.0, 0.0}, {10.0, 20.0}, {91.0, 0.0}};
  mln_screen_point points[] = {{-1.0, -2.0}, {-3.0, -4.0}, {-5.0, -6.0}};
  const mln_screen_point points_before[3] = {
    {-1.0, -2.0}, {-3.0, -4.0}, {-5.0, -6.0}
  };
  MLN_TEST_INVALID(mln_view_converter_pixels_for_lat_lngs(
    converter, coordinates, 3, points, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "latitude"));
  MLN_TEST_INVALID(mln_view_converter_pixels_for_lat_lngs(
    converter, NULL, 1, points, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "coordinates"));
  MLN_TEST_INVALID(mln_view_converter_pixels_for_lat_lngs(
    converter, coordinates, 1, NULL, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "out_points"));
  MLN_TEST_INVALID(mln_view_converter_pixels_for_lat_lngs(
    MLN_HANDLE_NULL, coordinates, 1, points, NULL
  ));
  TEST_ASSERT_EQUAL_MEMORY(points_before, points, sizeof(points));

  const mln_screen_point invalid[] = {{0.0, 0.0}, {20.0, 10.0}, {0.0, NAN}};
  mln_lat_lng outputs[] = {{-1.0, -2.0}, {-3.0, -4.0}, {-5.0, -6.0}};
  const mln_lat_lng outputs_before[3] = {
    {-1.0, -2.0}, {-3.0, -4.0}, {-5.0, -6.0}
  };
  for (size_t index = 0; index < 2; ++index) {
    const bool wrapped = index == 0;
    MLN_TEST_INVALID(mln_view_converter_lat_lngs_for_pixels(
      converter, invalid, 3, wrapped, outputs, MLN_TEST_DIAGNOSTIC
    ));
    TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "finite"));
    MLN_TEST_INVALID(mln_view_converter_lat_lngs_for_pixels(
      converter, NULL, 1, wrapped, outputs, MLN_TEST_DIAGNOSTIC
    ));
    TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "points"));
    MLN_TEST_INVALID(mln_view_converter_lat_lngs_for_pixels(
      converter, invalid, 1, wrapped, NULL, MLN_TEST_DIAGNOSTIC
    ));
    TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "out_coordinates"));
    MLN_TEST_INVALID(mln_view_converter_lat_lngs_for_pixels(
      MLN_HANDLE_NULL, invalid, 1, wrapped, outputs, NULL
    ));
  }
  TEST_ASSERT_EQUAL_MEMORY(outputs_before, outputs, sizeof(outputs));

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void north_direction_and_bearing_for_heading_follow_camera(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_camera_update update = {
    .size = sizeof(mln_camera_update),
    .camera = {.size = sizeof(mln_camera_options)},
  };
  update.mode = MLN_CAMERA_UPDATE_MODE_JUMP;
  update.camera.fields = MLN_CAMERA_OPTION_BEARING | MLN_CAMERA_OPTION_ZOOM;
  update.camera.zoom = 10.0;
  update.camera.bearing = 35.0;
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &update, &completion.descriptor, NULL)
  );

  mln_map_snapshot snapshot = {.size = sizeof(mln_map_snapshot)};
  MLN_TEST_OK(mln_map_get_snapshot(map, &snapshot, NULL));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_NORTH_DIRECTION_ANGLE, snapshot.north_direction.kind
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, -35.0, snapshot.north_direction.data.angle_degrees
  );

  mln_view_converter converter = mln_test_map_create_view_converter(map);
  mln_view_location_info info = {.size = sizeof(info)};
  MLN_TEST_OK(
    mln_view_converter_get_location_info(converter, NULL, 0, &info, NULL)
  );
  TEST_ASSERT_TRUE(info.is_geographic);
  TEST_ASSERT_EQUAL_UINT32(0, info.fields);

  MLN_TEST_OK(mln_view_converter_get_location_info(
    converter, NULL, MLN_VIEW_LOCATION_INFO_NORTH_DIRECTION, &info, NULL
  ));
  TEST_ASSERT_EQUAL_UINT32(MLN_VIEW_LOCATION_INFO_NORTH_DIRECTION, info.fields);
  TEST_ASSERT_EQUAL_UINT32(MLN_NORTH_DIRECTION_ANGLE, info.north_direction.kind);
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, -35.0, info.north_direction.data.angle_degrees
  );

  const mln_lat_lng north_pole = {.latitude = 90.0, .longitude = 0.0};
  mln_view_location_info at_pole = {.size = sizeof(at_pole)};
  MLN_TEST_OK(mln_view_converter_get_location_info(
    converter, &north_pole, MLN_VIEW_LOCATION_INFO_NORTH_DIRECTION, &at_pole,
    NULL
  ));
  TEST_ASSERT_EQUAL_UINT32(
    MLN_VIEW_LOCATION_INFO_NORTH_DIRECTION, at_pole.fields
  );
  TEST_ASSERT_EQUAL_UINT32(
    MLN_NORTH_DIRECTION_AT_POLE, at_pole.north_direction.kind
  );
  TEST_ASSERT_EQUAL_UINT32(MLN_POLE_NORTH, at_pole.north_direction.data.pole);

  MLN_TEST_INVALID(mln_view_converter_get_location_info(
    converter, NULL, 1U << 31U, &info, NULL
  ));

  mln_view_converter_bearing_result heading = {.size = sizeof(heading)};
  MLN_TEST_OK(mln_view_converter_get_bearing_for_heading(
    converter, NULL, 0.0, &heading, NULL
  ));
  TEST_ASSERT_TRUE(heading.has_bearing);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 0.0, heading.bearing);

  const mln_lat_lng nyc = {.latitude = 40.0, .longitude = -74.0};
  MLN_TEST_OK(mln_view_converter_get_bearing_for_heading(
    converter, &nyc, 90.0, &heading, NULL
  ));
  TEST_ASSERT_TRUE(heading.has_bearing);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 90.0, heading.bearing);

  MLN_TEST_OK(mln_view_converter_get_bearing_for_heading(
    converter, &north_pole, 0.0, &heading, NULL
  ));
  TEST_ASSERT_FALSE(heading.has_bearing);

  MLN_TEST_INVALID(mln_view_converter_get_bearing_for_heading(
    converter, NULL, NAN, &heading, NULL
  ));

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void world_points_round_trip_and_reject_invalid_inputs(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  const mln_lat_lng coords[] = {
    {.latitude = 0.0, .longitude = 0.0},
    {.latitude = 0.0, .longitude = 360.0},
  };
  mln_world_point world[2] = {0};
  MLN_TEST_OK(mln_view_converter_world_points_for_lat_lngs(
    converter, coords, 2, world, NULL
  ));
  TEST_ASSERT_DOUBLE_WITHIN(1e-12, 0.5, world[0].x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-12, 0.5, world[0].y);
  TEST_ASSERT_DOUBLE_WITHIN(1e-12, 1.5, world[1].x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-12, 0.5, world[1].y);

  mln_lat_lng wrapped[2] = {0};
  mln_lat_lng unwrapped[2] = {0};
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_world_points(
    converter, world, 2, true, wrapped, NULL
  ));
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_world_points(
    converter, world, 2, false, unwrapped, NULL
  ));
  TEST_ASSERT_DOUBLE_WITHIN(1e-12, 0.0, wrapped[1].longitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-12, 360.0, unwrapped[1].longitude);

  const mln_world_point bad = {.x = NAN, .y = 0.5};
  mln_lat_lng untouched = {.latitude = -9.0, .longitude = -9.0};
  MLN_TEST_INVALID(mln_view_converter_lat_lngs_for_world_points(
    converter, &bad, 1, true, &untouched, NULL
  ));
  TEST_ASSERT_EQUAL_DOUBLE(-9.0, untouched.latitude);

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(conversions_reject_invalid_inputs_without_writing_outputs);
  RUN_TEST(converter_outlives_its_source_map_and_runtime);
  RUN_TEST(
    converter_follows_committed_extent_viewport_and_camera_projection
  );
  RUN_TEST(a_converter_without_a_view_converts_for_the_maps_view);
  RUN_TEST(creation_rejects_invalid_views);
  RUN_TEST(a_globe_view_hides_the_far_side);
  RUN_TEST(a_mercator_view_hides_no_location);
  RUN_TEST(a_view_converter_ignores_the_maps_constraints);
  RUN_TEST(setters_apply_before_return);
  RUN_TEST(converter_setters_reject_invalid_values);
  RUN_TEST(unwrapped_conversion_preserves_world_copies);
  RUN_TEST(meters_per_pixel_follows_the_converter_camera);
  RUN_TEST(north_direction_and_bearing_for_heading_follow_camera);
  RUN_TEST(world_points_round_trip_and_reject_invalid_inputs);
  RUN_TEST(converter_handles_are_callable_from_foreign_threads);
}
