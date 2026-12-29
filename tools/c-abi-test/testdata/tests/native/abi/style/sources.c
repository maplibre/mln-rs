// Style sources, the JSON they report, and the settings that their JSON
// doesn't fix.
//
// URL sources start loading as soon as they are added, so every case that adds
// one serves the suite's resources through a provider that fails the rest.

#include "support/style.h"
#include "support/test_support.h"

#define SOURCE_JSON_CAPACITY 1024

static void add_source_json(mln_map map, const char* id, const char* json) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      mln_buffer_view_from_cstr(id), mln_json_cstr(json)
    },
    rpc.mailbox, 1, NULL
  ));
}

// The JSON of the source `id`, which must exist.
static void read_source(
  mln_map map, const char* id, char out[SOURCE_JSON_CAPACITY]
) {
  TEST_ASSERT_TRUE_MESSAGE(
    mln_test_style_read_source(map, id, out, SOURCE_JSON_CAPACITY), id
  );
}

static void a_source_reports_its_style_json(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, NULL, 0);

  add_source_json(
    map, "remote", "{\"type\":\"raster\",\"url\":\"fixture://tiles.json\"}"
  );
  add_source_json(
    map, "inline",
    "{\"type\":\"vector\",\"attribution\":\"Fixture "
    "tiles\",\"tiles\":[\"fixture://a/{z}/{x}/{y}.mvt\",\"fixture://b/{z}/{x}/"
    "{y}.mvt\"]}"
  );
  add_source_json(
    map, "geojson",
    "{\"type\":\"geojson\",\"data\":\"fixture://first.geojson\"}"
  );
  MLN_TEST_RPC_OK(mln_rpc_set_geo_json_source_url(
    &rpc.client, map,
    (mln_msg_source_url){
      MLN_BUFFER_LITERAL("geojson"),
      MLN_BUFFER_LITERAL("fixture://second.geojson")
    },
    rpc.mailbox, 1, NULL
  ));

  char json[SOURCE_JSON_CAPACITY];
  // The TileJSON never loads, so the source has no attribution.
  read_source(map, "remote", json);
  TEST_ASSERT_EQUAL_STRING(
    "{\"type\":\"raster\",\"url\":\"fixture://tiles.json\",\"tileSize\":512}",
    json
  );
  read_source(map, "inline", json);
  TEST_ASSERT_EQUAL_STRING(
    "{\"type\":\"vector\",\"tiles\":[\"fixture://a/{z}/{x}/{y}.mvt\","
    "\"fixture://b/{z}/{x}/{y}.mvt\"],\"attribution\":\"Fixture tiles\"}",
    json
  );
  read_source(map, "geojson", json);
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(json, "\"data\":\"fixture://second.geojson\""), json
  );
  TEST_ASSERT_FALSE(mln_test_style_source_exists(map, "missing"));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

// Sources whose JSON round-trips: what a source reports adds a source that
// reports the same.
static const char* const round_trip_sources[] = {
  "{\"type\":\"geojson\",\"data\":{\"type\":\"FeatureCollection\","
  "\"features\":[]},\"minzoom\":3,\"maxzoom\":12,\"buffer\":64,"
  "\"tolerance\":0.5,\"cluster\":true,\"clusterRadius\":40,"
  "\"clusterMaxZoom\":10,\"clusterMinPoints\":3,"
  "\"clusterProperties\":{\"total\":[\"+\",[\"get\",\"weight\"]]},"
  "\"filter\":[\"==\",[\"get\",\"kind\"],\"a\"],\"attribution\":\"Points\"}",
  "{\"type\":\"raster-dem\",\"tiles\":[\"fixture://dem/{z}/{x}/{y}.png\"],"
  "\"encoding\":\"custom\",\"redFactor\":0.1,\"greenFactor\":2,"
  "\"blueFactor\":3,\"baseShift\":100,\"tileSize\":256}",
  "{\"type\":\"vector\",\"tiles\":[\"fixture://a/{z}/{x}/{y}.mvt\"],"
  "\"scheme\":\"tms\",\"bounds\":[-10,-20,30,40],\"encoding\":\"mlt\","
  "\"promoteId\":{\"roads\":\"osm_id\"}}",
  "{\"type\":\"image\",\"coordinates\":[[2,1],[3,1],[3,0],[2,0]]}",
};

static void a_sources_json_adds_the_same_source(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, NULL, 0);
  for (size_t index = 0;
       index < sizeof(round_trip_sources) / sizeof(round_trip_sources[0]);
       index += 1) {
    add_source_json(map, "original", round_trip_sources[index]);
    char reported[SOURCE_JSON_CAPACITY];
    read_source(map, "original", reported);
    add_source_json(map, "copy", reported);
    char copied[SOURCE_JSON_CAPACITY];
    read_source(map, "copy", copied);
    TEST_ASSERT_EQUAL_STRING_MESSAGE(
      reported, copied, round_trip_sources[index]
    );
    MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
      &rpc.client, map, MLN_BUFFER_LITERAL("original"), rpc.mailbox, 1, NULL
    ));
    MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
      &rpc.client, map, MLN_BUFFER_LITERAL("copy"), rpc.mailbox, 1, NULL
    ));
  }
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

// A GeoJSON source keeps the attribution it was added with when new data
// replaces its data, and omits `data` from its JSON, which still adds a source.
static void geojson_data_set_through_the_api_leaves_the_sources_json(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_source_json(
    map, "attributed",
    "{\"type\":\"geojson\",\"data\":{\"type\":\"FeatureCollection\","
    "\"features\":[]},\"attribution\":\"Fixture data\"}"
  );
  MLN_TEST_RPC_OK(mln_rpc_set_geo_json_source_data(
    &rpc.client, map, MLN_BUFFER_LITERAL("attributed"),
    MLN_BUFFER_LITERAL("{\"type\":\"Point\",\"coordinates\":[0,0]}"),
    rpc.mailbox, 1, NULL
  ));
  char json[SOURCE_JSON_CAPACITY];
  read_source(map, "attributed", json);
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(json, "\"attribution\":\"Fixture data\""), json
  );
  TEST_ASSERT_NULL_MESSAGE(strstr(json, "\"data\""), json);
  add_source_json(map, "readded", json);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void sources_list_in_style_order_with_their_json(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, NULL, 0);
  mln_test_load_style_and_wait(
    map,
    MLN_BUFFER_LITERAL(
      "{\"version\":8,\"sources\":{\"first\":" MLN_TEST_EMPTY_GEOJSON_SOURCE
      ",\"second\":" MLN_TEST_EMPTY_GEOJSON_SOURCE "},\"layers\":[]}"
    )
  );
  add_source_json(
    map, "third",
    "{\"type\":\"vector\",\"attribution\":\"Third "
    "tiles\",\"tiles\":[\"fixture://tiles/{z}/{x}/{y}\"]}"
  );
  MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
    &rpc.client, map, MLN_BUFFER_LITERAL("first"), rpc.mailbox, 1, NULL
  ));

  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_style_sources_json(&rpc.client, map, rpc.mailbox, 1, NULL)
  );
  char list[2 * SOURCE_JSON_CAPACITY];
  bool found = false;
  MLN_TEST_OK(mln_test_rpc_text(&rpc, list, sizeof(list), &found));
  TEST_ASSERT_TRUE(found);

  char second[SOURCE_JSON_CAPACITY];
  char third[SOURCE_JSON_CAPACITY];
  read_source(map, "second", second);
  read_source(map, "third", third);
  char expected[2 * SOURCE_JSON_CAPACITY];
  snprintf(
    expected, sizeof(expected), "{\"second\":%s,\"third\":%s}", second, third
  );
  TEST_ASSERT_EQUAL_STRING(expected, list);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

static bool source_json_contains(
  mln_map map, const char* id, const char* fragment
) {
  char json[SOURCE_JSON_CAPACITY];
  read_source(map, id, json);
  return strstr(json, fragment) != NULL;
}

// The settings change together, or not at all, and show in the source's JSON.
static void source_options_change_together_or_not_at_all(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  const mln_buffer_view points = MLN_BUFFER_LITERAL("points");
  const mln_buffer_view vector = MLN_BUFFER_LITERAL("vector");
  add_source_json(map, "points", MLN_TEST_EMPTY_GEOJSON_SOURCE);
  add_source_json(
    map, "vector",
    "{\"type\":\"vector\",\"tiles\":[\"fixture://tiles/{z}/{x}/{y}\"]}"
  );

  mln_msg_source_options options = {
    .source_id = points,
    .is_volatile = {true, true},
    .synchronous_tiling = {true, true}
  };
  MLN_TEST_RPC_OK(mln_rpc_set_style_source_options(
    &rpc.client, map, options, rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(source_json_contains(map, "points", "\"volatile\":true"));
  TEST_ASSERT_TRUE(
    source_json_contains(map, "points", "\"synchronousUpdate\":true")
  );
  options.is_volatile.value = options.synchronous_tiling.value = false;
  MLN_TEST_RPC_OK(mln_rpc_set_style_source_options(
    &rpc.client, map, options, rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_FALSE(source_json_contains(map, "points", "\"volatile\""));
  TEST_ASSERT_TRUE(
    source_json_contains(map, "points", "\"synchronousUpdate\":false")
  );

  // Synchronous tiling belongs to GeoJSON sources, so the volatility that
  // comes with it doesn't change either.
  options.source_id = vector;
  options.is_volatile.value = options.synchronous_tiling.value = true;
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not a GeoJSON source",
    mln_rpc_set_style_source_options(
      &rpc.client, map, options, rpc.mailbox, 1, NULL
    )
  );
  TEST_ASSERT_FALSE(source_json_contains(map, "vector", "\"volatile\""));
  options.synchronous_tiling.present = false;
  MLN_TEST_RPC_OK(mln_rpc_set_style_source_options(
    &rpc.client, map, options, rpc.mailbox, 1, NULL
  ));
  TEST_ASSERT_TRUE(source_json_contains(map, "vector", "\"volatile\":true"));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void an_in_use_source_removal_fails_and_leaves_the_source(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  const mln_buffer_view in_use = MLN_BUFFER_LITERAL("in-use");
  add_source_json(map, "in-use", MLN_TEST_EMPTY_GEOJSON_SOURCE);
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = MLN_JSON_LITERAL(
        "{\"id\":\"user\",\"type\":\"circle\",\"source\":\"in-use\"}"
      )
    },
    rpc.mailbox, 1, NULL
  ));

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, "source \"in-use\" is used by layer \"user\"",
    mln_rpc_remove_style_source(&rpc.client, map, in_use, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "in-use"));

  MLN_TEST_RPC_OK(mln_rpc_remove_style_layer(
    &rpc.client, map, MLN_BUFFER_LITERAL("user"), rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(
    mln_rpc_remove_style_source(&rpc.client, map, in_use, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_FALSE(mln_test_style_source_exists(map, "in-use"));
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static const mln_msg_image_corners moved = {{5, 6}, {5, 7}, {4, 7}, {4, 6}};
static const uint8_t pixels[16] = {
  255, 0, 0, 255, 0, 255, 0, 255, 0, 0, 255, 255, 255, 255, 255, 255,
};

typedef struct image_source_case {
  const char* fragment;
  mln_msg_image_source_update options;
  mln_buffer_view payload;
} image_source_case;

static void image_sources_take_corners_images_and_urls(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, NULL, 0);
  const mln_buffer_view image_source = MLN_BUFFER_LITERAL("image");
  add_source_json(
    map, "image",
    "{\"type\":\"image\",\"coordinates\":[[2,1],[3,1],[3,0],[2,0]]}"
  );
  char json[SOURCE_JSON_CAPACITY];
  read_source(map, "image", json);
  TEST_ASSERT_EQUAL_STRING(
    "{\"type\":\"image\",\"coordinates\":[[2.0,1.0],[3.0,1.0],[3.0,0.0],[2.0,"
    "0.0]]}",
    json
  );

  mln_msg_image_source_update options = {
    .source_id = image_source,
    .coordinates = {true, moved},
    .image = {true, {2, 2, 8}},
  };
  MLN_TEST_RPC_OK(mln_rpc_update_image_source(
    &rpc.client, map, options, (mln_buffer_view){pixels, sizeof(pixels)},
    rpc.mailbox, 1, NULL
  ));
  read_source(map, "image", json);
  TEST_ASSERT_EQUAL_STRING(
    "{\"type\":\"image\",\"coordinates\":[[6.0,5.0],[7.0,5.0],[7.0,4.0],[6.0,"
    "4.0]]}",
    json
  );
  // A URL replaces the image, and the corners stay.
  options = (mln_msg_image_source_update){
    .source_id = image_source,
    .url = {true, MLN_BUFFER_LITERAL("fixture://image.png")},
  };
  MLN_TEST_RPC_OK(mln_rpc_update_image_source(
    &rpc.client, map, options, (mln_buffer_view){0}, rpc.mailbox, 1, NULL
  ));
  read_source(map, "image", json);
  TEST_ASSERT_EQUAL_STRING(
    "{\"type\":\"image\",\"url\":\"fixture://image.png\",\"coordinates\":[["
    "6.0,5.0],[7.0,5.0],[7.0,4.0],[6.0,4.0]]}",
    json
  );

  const image_source_case refused[] = {
    {"must not set both a url and an image",
     {.source_id = image_source,
      .url = {true, MLN_BUFFER_LITERAL("fixture://image.png")},
      .image = {true, {2, 2, 8}}},
     {pixels, sizeof(pixels)}},
    {"latitude must be finite",
     {.source_id = image_source,
      .coordinates = {true, {{91, 0}, {1, 1}, {0, 1}, {0, 0}}}},
     {0}},
    {"byte_length is too small",
     {.source_id = image_source, .image = {true, {2, 2, 8}}},
     {pixels, 15}},
    {"url must not be empty",
     {.source_id = image_source, .url = {true, {0}}},
     {0}},
    {"pixels require an image layout",
     {.source_id = image_source},
     {pixels, sizeof(pixels)}},
  };
  mln_test_rpc client = mln_test_rpc_open();
  for (size_t index = 0; index < sizeof(refused) / sizeof(refused[0]);
       ++index) {
    MLN_TEST_INVALID(mln_rpc_update_image_source(
      &client.client, map, refused[index].options, refused[index].payload,
      client.mailbox, 1, MLN_TEST_DIAGNOSTIC
    ));
    TEST_ASSERT_NOT_NULL_MESSAGE(
      strstr(mln_test_last_error(), refused[index].fragment),
      mln_test_last_error()
    );
  }
  mln_test_rpc_close(&client);
  options = (mln_msg_image_source_update){
    .source_id = MLN_BUFFER_LITERAL("geojson"), .coordinates = {true, moved}
  };
  add_source_json(map, "geojson", MLN_TEST_EMPTY_GEOJSON_SOURCE);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not an image source",
    mln_rpc_update_image_source(
      &rpc.client, map, options, (mln_buffer_view){0}, rpc.mailbox, 1, NULL
    )
  );
  options.source_id = MLN_BUFFER_LITERAL("missing");
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "source \"missing\" does not exist",
    mln_rpc_update_image_source(
      &rpc.client, map, options, (mln_buffer_view){0}, rpc.mailbox, 1, NULL
    )
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

static void video_sources_play_pause_seek_and_move(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, NULL, 0);
  const mln_buffer_view video = MLN_BUFFER_LITERAL("video");
  const mln_buffer_view geojson = MLN_BUFFER_LITERAL("geojson");
  add_source_json(
    map, "video",
    "{\"type\":\"video\",\"urls\":[\"fixture://video.mp4\"],"
    "\"coordinates\":[[2,1],[3,1],[3,0],[2,0]]}"
  );
  char json[SOURCE_JSON_CAPACITY];
  read_source(map, "video", json);
  TEST_ASSERT_NOT_NULL_MESSAGE(strstr(json, "fixture://video.mp4"), json);

  const mln_msg_video_source_update pause_and_seek = {
    .source_id = geojson,
    .playback = {true, MLN_VIDEO_PLAYBACK_PAUSED},
    .position_ms = {true, 1500.0},
  };
  mln_msg_video_source_update move_only = {
    .source_id = video, .coordinates = {true, moved}
  };
  MLN_TEST_RPC_OK(mln_rpc_update_video_source(
    &rpc.client, map, move_only, rpc.mailbox, 1, NULL
  ));
  read_source(map, "video", json);
  TEST_ASSERT_NOT_NULL_MESSAGE(
    strstr(json, "\"coordinates\":[[6.0,5.0]"), json
  );

  mln_test_rpc client = mln_test_rpc_open();
  const mln_msg_video_source_update negative_seek = {
    .source_id = video, .position_ms = {true, -1.0}
  };
  MLN_TEST_INVALID(mln_rpc_update_video_source(
    &client.client, map, negative_seek, client.mailbox, 1, NULL
  ));
  mln_test_rpc_close(&client);
  add_source_json(map, "geojson", MLN_TEST_EMPTY_GEOJSON_SOURCE);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not a video source",
    mln_rpc_update_video_source(
      &rpc.client, map, pause_and_seek, rpc.mailbox, 1, NULL
    )
  );
  move_only.source_id = MLN_BUFFER_LITERAL("missing");
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "source \"missing\" does not exist",
    mln_rpc_update_video_source(
      &rpc.client, map, move_only, rpc.mailbox, 1, NULL
    )
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

MLN_TEST_GROUP {
  RUN_TEST(a_source_reports_its_style_json);
  RUN_TEST(a_sources_json_adds_the_same_source);
  RUN_TEST(geojson_data_set_through_the_api_leaves_the_sources_json);
  RUN_TEST(sources_list_in_style_order_with_their_json);
  RUN_TEST(source_options_change_together_or_not_at_all);
  RUN_TEST(an_in_use_source_removal_fails_and_leaves_the_source);
  RUN_TEST(image_sources_take_corners_images_and_urls);
  RUN_TEST(video_sources_play_pause_seek_and_move);
}
