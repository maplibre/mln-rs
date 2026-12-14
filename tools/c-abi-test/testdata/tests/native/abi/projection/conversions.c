#include "support/test_support.h"

static mln_screen_point pixel_for(
  mln_view_converter converter, mln_lat_lng coordinate
) {
  mln_screen_point point = {0};
  MLN_TEST_OK(mln_view_converter_pixels_for_lat_lngs(
    converter, &coordinate, 1, &point, NULL
  ));
  return point;
}

static mln_lat_lng coordinate_for(
  mln_view_converter converter, mln_screen_point point
) {
  mln_lat_lng coordinate = {0};
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_pixels(
    converter, &point, 1, true, &coordinate, NULL
  ));
  return coordinate;
}

static void conversions_agree_singly_and_in_batches_and_invert(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map_create_options options = mln_test_map_options();
  options.initial_extent.width = 200;
  options.initial_extent.height = 100;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_camera_update update = {
    .size = sizeof(mln_camera_update),
    .camera = {.size = sizeof(mln_camera_options)}
  };
  update.camera.fields = MLN_CAMERA_OPTION_CENTER | MLN_CAMERA_OPTION_ZOOM;
  update.camera.center.latitude = 0.0;
  update.camera.center.longitude = 0.0;
  update.camera.zoom = 2.0;
  MLN_TEST_AWAIT_OK(
    mln_map_update_camera(map, &update, &completion.descriptor, NULL)
  );

  mln_view_converter converter = mln_test_map_create_view_converter(map);

  const mln_lat_lng coordinates[2] = {
    {.latitude = 0.0, .longitude = 0.0},
    {.latitude = 10.0, .longitude = 20.0},
  };
  const mln_screen_point center = pixel_for(converter, coordinates[0]);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 100.0, center.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 50.0, center.y);
  const mln_screen_point north_east = pixel_for(converter, coordinates[1]);
  TEST_ASSERT_GREATER_THAN_DOUBLE(center.x, north_east.x);
  TEST_ASSERT_LESS_THAN_DOUBLE(center.y, north_east.y);

  mln_screen_point points[2] = {0};
  MLN_TEST_OK(mln_view_converter_pixels_for_lat_lngs(
    converter, coordinates, 2, points, NULL
  ));
  const mln_screen_point singles[2] = {center, north_east};
  for (size_t index = 0; index < 2; index += 1) {
    TEST_ASSERT_EQUAL_DOUBLE(singles[index].x, points[index].x);
    TEST_ASSERT_EQUAL_DOUBLE(singles[index].y, points[index].y);
    const mln_lat_lng back = coordinate_for(converter, singles[index]);
    TEST_ASSERT_DOUBLE_WITHIN(1e-6, coordinates[index].latitude, back.latitude);
    TEST_ASSERT_DOUBLE_WITHIN(
      1e-6, coordinates[index].longitude, back.longitude
    );
  }

  mln_lat_lng round_trip[2] = {0};
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_pixels(
    converter, points, 2, true, round_trip, NULL
  ));
  for (size_t index = 0; index < 2; index += 1) {
    TEST_ASSERT_DOUBLE_WITHIN(
      1e-6, coordinates[index].latitude, round_trip[index].latitude
    );
    TEST_ASSERT_DOUBLE_WITHIN(
      1e-6, coordinates[index].longitude, round_trip[index].longitude
    );
  }

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void empty_batches_convert_to_empty_results(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  MLN_TEST_OK(
    mln_view_converter_pixels_for_lat_lngs(converter, NULL, 0, NULL, NULL)
  );
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_pixels(
    converter, NULL, 0, true, NULL, NULL
  ));
  MLN_TEST_OK(mln_view_converter_lat_lngs_for_pixels(
    converter, NULL, 0, false, NULL, NULL
  ));

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A converter's camera keeps the copy of the world that its center is given
// in, as the map's does.
static void a_converters_camera_keeps_its_centers_world_copy(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_view_converter converter = mln_test_map_create_view_converter(map);

  mln_camera_options camera = {
    .size = sizeof(mln_camera_options), .fields = MLN_CAMERA_OPTION_CENTER
  };
  camera.center.latitude = 10.0;
  camera.center.longitude = 190.0;
  MLN_TEST_OK(mln_view_converter_set_camera(converter, &camera, NULL));
  mln_view_converter_camera_result result = {
    .size = sizeof(mln_view_converter_camera_result)
  };
  MLN_TEST_OK(mln_view_converter_get_camera(converter, &result, NULL));
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 190.0, result.camera.center.longitude);

  mln_handle_dispose(converter, NULL);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(conversions_agree_singly_and_in_batches_and_invert);
  RUN_TEST(empty_batches_convert_to_empty_results);
  RUN_TEST(a_converters_camera_keeps_its_centers_world_copy);
}
