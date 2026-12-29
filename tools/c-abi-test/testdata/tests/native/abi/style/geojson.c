// GeoJSON sources and the data they hold.

#include "support/style.h"
#include "support/test_support.h"

// One point at the map's center, named so a query can tell datasets apart.
#define POINT_COLLECTION(name)                                           \
  "{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Feature\"," \
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,0]},"             \
  "\"properties\":{\"name\":\"" name "\"}}]}"

#define EMPTY_COLLECTION "{\"type\":\"FeatureCollection\",\"features\":[]}"

// Adds a GeoJSON source named `id` with no features and `options`, members of
// its JSON such as `"cluster":true`, or the defaults when null.
static void add_source(mln_map map, const char* id, const char* options) {
  char json[256];
  snprintf(
    json, sizeof(json), "{\"type\":\"geojson\",\"data\":%s%s%s}",
    EMPTY_COLLECTION, options == NULL ? "" : ",", options == NULL ? "" : options
  );
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      mln_buffer_view_from_cstr(id), mln_json_cstr(json)
    },
    rpc.mailbox, 1, NULL
  ));
}

static void set_data(mln_map map, const char* id, const char* json) {
  MLN_TEST_RPC_OK(mln_rpc_set_geo_json_source_data(
    &rpc.client, map, mln_buffer_view_from_cstr(id),
    mln_buffer_view_from_cstr(json), rpc.mailbox, 1, NULL
  ));
}

// Adds a circle layer that draws `source`, so the source's tiles render.
static void draw_source(mln_map map, const char* source) {
  char layer[160];
  snprintf(
    layer, sizeof(layer),
    "{\"id\":\"%s-dots\",\"type\":\"circle\",\"source\":\"%s\"}", source, source
  );
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){.json = mln_json_cstr(layer)}, rpc.mailbox,
    1, NULL
  ));
}

typedef struct source_query {
  const mln_test_render_fixture* fixture;
  const char* const* sources;
  size_t source_count;
  // The features each source must hold, and text the first must contain.
  size_t count;
  const char* text;
} source_query;

static bool sources_hold_the_features(void* context) {
  const source_query* query = context;
  for (size_t index = 0; index < query->source_count; index += 1) {
    const mln_test_feature_list list =
      mln_test_style_query_source(query->fixture, query->sources[index], NULL);
    if (
      list.status != MLN_STATUS_OK || list.count != query->count ||
      (query->text != NULL &&
       strstr(list.features[0].feature, query->text) == NULL)
    ) {
      return false;
    }
  }
  return true;
}

static const char trailing_bytes[] = EMPTY_COLLECTION "garbage";
static const char embedded_nul[] = EMPTY_COLLECTION "\0garbage";
static const char point_and_collection[] =
  "{\"type\":\"FeatureCollection\",\"features\":["
  "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
  "\"coordinates\":[-122.5,37.7]},\"properties\":{}},"
  "{\"type\":\"Feature\",\"geometry\":{\"type\":\"GeometryCollection\","
  "\"geometries\":[{\"type\":\"Point\",\"coordinates\":[-122.4,37.8]}]},"
  "\"properties\":{}}]}";
static const char bare_point[] =
  "{\"type\":\"Point\",\"coordinates\":[-122.5,37.7]}";
static const char single_feature[] =
  "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
  "\"coordinates\":[-122.5,37.7]},\"properties\":{}}";

// Data that a source must refuse, and fragments of the diagnostic.
typedef struct geojson_data_case {
  const char* label;
  const char* source;
  const char* data;
  // Bytes of `data` to pass, or 0 for its length.
  size_t size;
  const char* fragments[3];
} geojson_data_case;

// Supercluster reads every feature geometry as a point, and the library
// clusters feature collections only, so a clustered source refuses anything
// else up front, naming the feature and the constraint.
static const geojson_data_case geojson_data_cases[] = {
  {"invalid UTF-8", "plain", "\xff", 1, {"not valid JSON"}},
  {"bytes after the document", "plain", trailing_bytes, 0, {"not valid JSON"}},
  {"an embedded NUL", "plain", embedded_nul, sizeof(embedded_nul) - 1, {NULL}},
  {"a clustered line string",
   "clustered",
   "{\"type\":\"FeatureCollection\",\"features\":[{\"type\":\"Feature\","
   "\"geometry\":{\"type\":\"LineString\",\"coordinates\":[[0,0],[1,1]]},"
   "\"properties\":{}}]}",
   0,
   {"LineString"}},
  {"a clustered geometry collection",
   "clustered",
   point_and_collection,
   0,
   {"point geometry on every feature", "feature 1", "GeometryCollection"}},
  {"a clustered bare geometry",
   "clustered",
   bare_point,
   0,
   {"requires a feature collection", "a bare geometry"}},
  {"a clustered single feature",
   "clustered",
   single_feature,
   0,
   {"a single feature"}},
};

// A source checks new data against its own options, and keeps the data it
// holds when it refuses new data.
static void a_source_validates_data_with_its_options(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  add_source(map, "plain", NULL);
  add_source(map, "clustered", "\"cluster\":true");
  set_data(map, "plain", POINT_COLLECTION("kept"));
  set_data(map, "clustered", POINT_COLLECTION("kept"));

  for (size_t index = 0;
       index < sizeof(geojson_data_cases) / sizeof(geojson_data_cases[0]);
       index += 1) {
    const geojson_data_case* row = &geojson_data_cases[index];
    const size_t size = row->size == 0 ? strlen(row->data) : row->size;
    mln_test_rpc update = mln_test_rpc_open();
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      MLN_STATUS_OK,
      mln_rpc_set_geo_json_source_data(
        &update.client, map, mln_buffer_view_from_cstr(row->source),
        mln_test_buffer_view(row->data, size), update.mailbox, 1, NULL
      ),
      row->label
    );
    mln_test_rpc_wait(&update);
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      MLN_STATUS_INVALID_ARGUMENT, update.reply.status, row->label
    );
    for (size_t fragment = 0; fragment < 3; fragment += 1) {
      if (row->fragments[fragment] != NULL) {
        mln_test_rpc_expect(
          &update, MLN_STATUS_INVALID_ARGUMENT, row->fragments[fragment]
        );
      }
    }
    mln_test_rpc_close(&update);
  }

  // The clustering constraints belong to clustering alone, so the same data
  // tiles fine without it, and an empty collection carries nothing to cluster.
  set_data(map, "plain", point_and_collection);
  set_data(map, "plain", bare_point);
  set_data(map, "plain", single_feature);
  set_data(map, "clustered", EMPTY_COLLECTION);
  set_data(map, "clustered", POINT_COLLECTION("kept"));

  // Rejected calls leave the correlation available for another submission.
  mln_test_rpc rejected = mln_test_rpc_open();
  const mln_buffer_view plain = MLN_BUFFER_LITERAL("plain");
  MLN_TEST_INVALID(mln_rpc_set_geo_json_source_data(
    &rejected.client, map, plain, MLN_BUFFER_LITERAL(""), rejected.mailbox, 1,
    NULL
  ));
  MLN_TEST_INVALID(mln_rpc_set_geo_json_source_url(
    &rejected.client, map, (mln_msg_source_url){plain, MLN_BUFFER_LITERAL("")},
    rejected.mailbox, 1, NULL
  ));
  MLN_TEST_INVALID(mln_call_async(
    MLN_OP_SET_GEO_JSON_SOURCE_URL, map, MLN_BUFFER_LITERAL(""),
    MLN_BUFFER_LITERAL("unexpected"), NULL, rejected.mailbox, 1, NULL, NULL
  ));
  mln_test_rpc_close(&rejected);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "does not exist",
    mln_rpc_set_geo_json_source_data(
      &rpc.client, map, MLN_BUFFER_LITERAL("missing"),
      MLN_BUFFER_LITERAL(EMPTY_COLLECTION), rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("raster"),
      MLN_JSON_LITERAL(
        "{\"type\":\"raster\",\"tiles\":[\"fixture://{z}/{x}/{y}.png\"]}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "is not a GeoJSON source",
    mln_rpc_set_geo_json_source_data(
      &rpc.client, map, MLN_BUFFER_LITERAL("raster"),
      MLN_BUFFER_LITERAL(EMPTY_COLLECTION), rpc.mailbox, 1, NULL
    )
  );

  mln_test_render_fixture fixture = {0};
  draw_source(map, "plain");
  draw_source(map, "clustered");
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  static const char* const sources[] = {"clustered"};
  source_query query = {
    .fixture = &fixture,
    .sources = sources,
    .source_count = 1,
    .count = 1,
    .text = "\"name\":\"kept\"",
  };
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, sources_hold_the_features, &query, "the kept feature"
  ));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Data set on one source after another shows the newest data, whichever
// earlier data the source skipped.
static void a_source_shows_the_newest_data(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  add_source(map, "points", NULL);
  draw_source(map, "points");

  mln_test_rpc first = mln_test_rpc_open();
  mln_test_rpc middle = mln_test_rpc_open();
  mln_test_rpc last = mln_test_rpc_open();
  const mln_buffer_view points = MLN_BUFFER_LITERAL("points");
  MLN_TEST_OK(mln_rpc_set_geo_json_source_data(
    &first.client, map, points, MLN_BUFFER_LITERAL(POINT_COLLECTION("first")),
    first.mailbox, 1, NULL
  ));
  MLN_TEST_OK(mln_rpc_set_geo_json_source_data(
    &middle.client, map, points, MLN_BUFFER_LITERAL(POINT_COLLECTION("middle")),
    middle.mailbox, 1, NULL
  ));
  char data[] = POINT_COLLECTION("last");
  MLN_TEST_OK(mln_rpc_set_geo_json_source_data(
    &last.client, map, points, mln_buffer_view_from_cstr(data), last.mailbox, 1,
    NULL
  ));
  memset(data, 0, sizeof(data));
  // The first update starts immediately. Only the waiting update can be
  // superseded.
  mln_test_rpc_wait(&first);
  mln_test_rpc_wait(&middle);
  mln_test_rpc_wait(&last);
  MLN_TEST_OK(first.reply.status);
  TEST_ASSERT_TRUE_MESSAGE(
    middle.reply.status == MLN_STATUS_OK ||
      middle.reply.status == MLN_STATUS_CANCELLED,
    "the middle data shows or is replaced"
  );
  MLN_TEST_OK(last.reply.status);
  mln_test_rpc_close(&first);
  mln_test_rpc_close(&middle);
  mln_test_rpc_close(&last);

  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  static const char* const sources[] = {"points"};
  source_query query = {
    .fixture = &fixture,
    .sources = sources,
    .source_count = 1,
    .count = 1,
    .text = "\"name\":\"last\"",
  };
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, sources_hold_the_features, &query, "the last feature"
  ));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Renders the points in a source with `options` and waits until the source
// holds `count` features, the first of which contains `text` when it is
// non-null.
static void render_points(
  const char* points, const char* options, size_t count, const char* text
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  add_source(map, "points", options);
  set_data(map, "points", points);
  draw_source(map, "points");

  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  static const char* const sources[] = {"points"};
  source_query query = {
    .fixture = &fixture,
    .sources = sources,
    .source_count = 1,
    .count = count,
    .text = text,
  };
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, sources_hold_the_features, &query, "clustered source"
  ));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Two points 11.25 degrees apart lie 16 pixels apart at zoom 0, because GeoJSON
// sources cluster on a fixed 512-pixel tile: a 15-pixel radius leaves them
// apart and a 17-pixel one joins them, unless the cluster needs more points
// than there are.
static void clustering_fields_decide_which_points_the_source_holds(void) {
  static const char points[] =
    "{\"type\":\"FeatureCollection\",\"features\":["
    "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
    "\"coordinates\":[0,0]},\"properties\":{}},"
    "{\"type\":\"Feature\",\"geometry\":{\"type\":\"Point\","
    "\"coordinates\":[11.25,0]},\"properties\":{}}]}";
  render_points(
    points, "\"cluster\":true,\"clusterMinPoints\":2,\"clusterRadius\":15", 2,
    NULL
  );
  render_points(
    points, "\"cluster\":true,\"clusterMinPoints\":2,\"clusterRadius\":17", 1,
    "\"point_count\":2"
  );
  render_points(
    points, "\"cluster\":true,\"clusterMinPoints\":3,\"clusterRadius\":17", 2,
    NULL
  );
}

static void a_url_source_loads_through_the_resource_provider(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  // Static, because a failing case leaves the provider running until the
  // harness reclaims the runtime.
  static mln_test_style_route routes[] = {
    {.url = "fixture://first.geojson", .body = POINT_COLLECTION("first")},
    {.url = "fixture://second.geojson", .body = POINT_COLLECTION("second")},
  };
  mln_test_style_server server;
  mln_test_style_serve(&server, runtime, routes, 2);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("points"),
      MLN_JSON_LITERAL(
        "{\"type\":\"geojson\",\"data\":\"fixture://first.geojson\"}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  draw_source(map, "points");

  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  static const char* const sources[] = {"points"};
  source_query query = {
    .fixture = &fixture,
    .sources = sources,
    .source_count = 1,
    .count = 1,
    .text = "\"name\":\"first\"",
  };
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, sources_hold_the_features, &query, "the first URL's feature"
  ));
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&routes[0].requests));

  MLN_TEST_RPC_OK(mln_rpc_set_geo_json_source_url(
    &rpc.client, map,
    (mln_msg_source_url){
      MLN_BUFFER_LITERAL("points"),
      MLN_BUFFER_LITERAL("fixture://second.geojson")
    },
    rpc.mailbox, 1, NULL
  ));
  query.text = "\"name\":\"second\"";
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, sources_hold_the_features, &query, "the second URL's feature"
  ));
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&routes[1].requests));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&server.host);
}

MLN_TEST_GROUP {
  RUN_TEST(a_source_validates_data_with_its_options);
  RUN_TEST(a_source_shows_the_newest_data);
  RUN_TEST(clustering_fields_decide_which_points_the_source_holds);
  RUN_TEST(a_url_source_loads_through_the_resource_provider);
}
