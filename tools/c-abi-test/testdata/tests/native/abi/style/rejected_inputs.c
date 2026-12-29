// Style commands that refuse their input or their target.

#include "support/style.h"
#include "support/test_support.h"

// One shared check guards every input that must not be empty, so one ID and
// one other view stand for them.
static void empty_views_are_rejected_at_submission(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const mln_buffer_view empty = MLN_BUFFER_LITERAL("");
  const mln_buffer_view id = MLN_BUFFER_LITERAL("id");
  const mln_buffer_view json = MLN_BUFFER_LITERAL("{}");

  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_INVALID(mln_rpc_add_style_source(
    &rpc.client, map, (mln_msg_add_source){empty, mln_json_text(json)}, rpc.mailbox, 1,
    MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(
    strstr(mln_test_last_error(), "source_id must not be empty")
  );
  const mln_msg_set_layer_property input = {id, empty, mln_json_text(json)};
  MLN_TEST_INVALID(mln_rpc_set_style_layer_property(
    &rpc.client, map, input, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(
    strstr(mln_test_last_error(), "property_name must not be empty")
  );
  mln_test_rpc_close(&rpc);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void style_commands_reject_invalid_inputs(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, NULL, 0);
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_set_style_image image = {
    .frame = {MLN_BUFFER_LITERAL("marker"), 1, 1, 4}
  };
  MLN_TEST_INVALID(mln_rpc_set_style_image(
    &rpc.client, map, image, (mln_buffer_view){NULL, 4}, rpc.mailbox, 1,
    MLN_TEST_DIAGNOSTIC
  ));
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "payload is null"));
  mln_test_rpc_close(&rpc);
  MLN_TEST_INVALID(
    mln_test_map_set_style_json(map, MLN_BUFFER_LITERAL("{\0}"))
  );
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "embedded NUL"));
  MLN_TEST_INVALID(
    mln_test_map_set_style_json(map, MLN_BUFFER_LITERAL("\xff"))
  );
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "UTF-8"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

static void source_commands_fail_on_the_wrong_source_type(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  static mln_test_style_route routes[] = {
    {.url = "fixture://taken.geojson", .body = "{}"},
  };
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, routes, 1);
  const mln_buffer_view taken = MLN_BUFFER_LITERAL("taken");
  const mln_buffer_view png = MLN_BUFFER_LITERAL("fixture://image.png");
  const mln_buffer_view geojson_url =
    MLN_BUFFER_LITERAL("fixture://taken.geojson");
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      taken, MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "style source",
    mln_rpc_add_style_source(
      &rpc.client, map,
      (mln_msg_add_source){
        MLN_BUFFER_LITERAL("unknown-type"),
        MLN_JSON_LITERAL("{\"type\":\"no-such-source-type\"}")
      },
      rpc.mailbox, 1, NULL
    )
  );
  const mln_msg_image_source_update image_url = {
    .source_id = taken, .url = {true, png}
  };
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not an image source",
    mln_rpc_update_image_source(
      &rpc.client, map, image_url, (mln_buffer_view){0}, rpc.mailbox, 1, NULL
    )
  );

  // A URL update and the synchronous tiling override belong to GeoJSON
  // sources alone.
  const mln_buffer_view image = MLN_BUFFER_LITERAL("image");
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      image, MLN_JSON_LITERAL(
               "{\"type\":\"image\",\"url\":\"fixture://image.png\","
               "\"coordinates\":[[2,1],[3,1],[3,0],[2,0]]}"
             )
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not a GeoJSON source",
    mln_rpc_set_geo_json_source_url(
      &rpc.client, map, (mln_msg_source_url){image, geojson_url}, rpc.mailbox,
      1, NULL
    )
  );
  const mln_buffer_view vector = MLN_BUFFER_LITERAL("vector");
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      vector,
      MLN_JSON_LITERAL(
        "{\"type\":\"vector\",\"tiles\":[\"fixture://tiles/{z}/{x}/{y}.mvt\"]}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  const mln_msg_source_options options = {
    .source_id = vector, .synchronous_tiling = {true, true}
  };
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not a GeoJSON source",
    mln_rpc_set_style_source_options(
      &rpc.client, map, options, rpc.mailbox, 1, NULL
    )
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

MLN_TEST_GROUP {
  RUN_TEST(empty_views_are_rejected_at_submission);
  RUN_TEST(style_commands_reject_invalid_inputs);
  RUN_TEST(source_commands_fail_on_the_wrong_source_type);
}
