#include "support/test_support.h"
#include "support/view.h"

static mln_msg_wire_screen_point pixel_for(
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

static mln_msg_wire_lat_lng coordinate_for(
  mln_map map, const mln_msg_map_view* view, mln_msg_wire_screen_point point
) {
  mln_msg_wire_lat_lng coordinate = {0};
  MLN_TEST_OK(mln_test_unproject(
    map,
    (mln_msg_unproject_pixels){
      .view = mln_test_saved_view(view), .points = {&point, 1}, .wrapped = true
    },
    &coordinate, NULL
  ));
  return coordinate;
}

static void conversions_agree_singly_and_in_batches_and_invert(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent.width = 200;
  options.initial_extent.height = 100;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_msg_camera_update update = {0};
  update.camera.center.present = true;
  update.camera.zoom.present = true;
  update.camera.center.value.latitude = 0.0;
  update.camera.center.value.longitude = 0.0;
  update.camera.zoom.value = 2.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );

  const mln_msg_wire_lat_lng coordinates[2] = {
    {.latitude = 0.0, .longitude = 0.0},
    {.latitude = 10.0, .longitude = 20.0},
  };
  const mln_msg_wire_screen_point center = pixel_for(map, NULL, coordinates[0]);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 100.0, center.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 50.0, center.y);
  const mln_msg_wire_screen_point north_east =
    pixel_for(map, NULL, coordinates[1]);
  TEST_ASSERT_GREATER_THAN_DOUBLE(center.x, north_east.x);
  TEST_ASSERT_LESS_THAN_DOUBLE(center.y, north_east.y);

  mln_msg_projected_point points[2] = {0};
  MLN_TEST_OK(mln_test_project(
    map, (mln_msg_project_coordinates){.coordinates = {coordinates, 2}}, points,
    NULL
  ));
  const mln_msg_wire_screen_point singles[2] = {center, north_east};
  for (size_t index = 0; index < 2; index += 1) {
    TEST_ASSERT_EQUAL_DOUBLE(singles[index].x, points[index].point.x);
    TEST_ASSERT_EQUAL_DOUBLE(singles[index].y, points[index].point.y);
    const mln_msg_wire_lat_lng back = coordinate_for(map, NULL, singles[index]);
    TEST_ASSERT_DOUBLE_WITHIN(1e-6, coordinates[index].latitude, back.latitude);
    TEST_ASSERT_DOUBLE_WITHIN(
      1e-6, coordinates[index].longitude, back.longitude
    );
  }

  mln_msg_wire_lat_lng round_trip[2] = {0};
  MLN_TEST_OK(mln_test_unproject(
    map, (mln_msg_unproject_pixels){.points = {singles, 2}, .wrapped = true},
    round_trip, NULL
  ));
  for (size_t index = 0; index < 2; index += 1) {
    TEST_ASSERT_DOUBLE_WITHIN(
      1e-6, coordinates[index].latitude, round_trip[index].latitude
    );
    TEST_ASSERT_DOUBLE_WITHIN(
      1e-6, coordinates[index].longitude, round_trip[index].longitude
    );
  }

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void empty_batches_convert_to_empty_results(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  MLN_TEST_OK(mln_test_project(
    map, (mln_msg_project_coordinates){.coordinates = {NULL, 0}}, NULL, NULL
  ));
  MLN_TEST_OK(mln_test_unproject(
    map, (mln_msg_unproject_pixels){.points = {NULL, 0}, .wrapped = true}, NULL,
    NULL
  ));
  MLN_TEST_OK(mln_test_unproject(
    map, (mln_msg_unproject_pixels){.points = {NULL, 0}, .wrapped = false},
    NULL, NULL
  ));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Explicit views keep the copy of the world that their center is given in.
static void explicit_view_keeps_its_centers_world_copy(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_rpc_client client = {0};
  mln_msg_map_view shifted;
  MLN_TEST_OK(mln_rpc_map_view(&client, map, &shifted, NULL));
  shifted.camera.center.latitude = 10.0;
  shifted.camera.center.longitude = 190.0;
  const mln_msg_wire_screen_point mid = {
    .x = shifted.extent.width / 2.0,
    .y = shifted.extent.height / 2.0,
  };
  mln_msg_wire_lat_lng unwrapped = {0};
  MLN_TEST_OK(mln_test_unproject(
    map,
    (mln_msg_unproject_pixels){
      .view = {true, shifted}, .points = {&mid, 1}, .wrapped = false
    },
    &unwrapped, NULL
  ));
  mln_rpc_close(&client);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 10.0, unwrapped.latitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-9, 190.0, unwrapped.longitude);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(conversions_agree_singly_and_in_batches_and_invert);
  RUN_TEST(empty_batches_convert_to_empty_results);
  RUN_TEST(explicit_view_keeps_its_centers_world_copy);
}
