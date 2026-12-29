// Feature queries against a render session's latest frame.
//
// The map is 64 x 64 at zoom 0 around (0, 0), so a longitude of 10 degrees
// lies about 14 pixels from the center.

#include <math.h>

#include "support/frames.h"
#include "support/map.h"
#include "support/resources.h"
#include "support/style.h"
#include "support/test_support.h"

// Two points, "west" at x 18 and "east" at x 46 on the center row. The
// "circles" layer draws both and the "halos" layer draws only the east one.
static const char points_style_json[] =
  "{\"version\":8,\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"FeatureCollection\",\"features\":["
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"west\",\"kind\":\"a\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[-10,0]}},"
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"east\",\"kind\":\"b\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[10,0]}}]}}},"
  "\"layers\":[{\"id\":\"circles\",\"type\":\"circle\",\"source\":\"points\","
  "\"paint\":{\"circle-radius\":4}},{\"id\":\"halos\",\"type\":\"circle\","
  "\"source\":\"points\",\"filter\":[\"==\",[\"get\",\"kind\"],\"b\"],"
  "\"paint\":{\"circle-radius\":4}}]}";

typedef struct rendered_count {
  const mln_test_render_fixture* fixture;
  size_t count;
} rendered_count;

static bool renders_count(void* context) {
  const rendered_count* wait = context;
  const mln_test_feature_list list =
    mln_test_style_query_rendered(wait->fixture);
  return list.status == MLN_STATUS_OK && list.count == wait->count;
}

// Loads `style`, attaches a render fixture, and renders until the whole
// viewport holds `rendered` features.
static void render_style(
  mln_runtime runtime, mln_map map, mln_buffer_view style, size_t rendered,
  mln_test_render_fixture* fixture
) {
  mln_test_load_style_and_wait(map, style);
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, fixture));
  rendered_count wait = {.fixture = fixture, .count = rendered};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    fixture, renders_count, &wait, "the style's features to render"
  ));
}

static bool feature_named(const mln_test_feature* feature, const char* name) {
  char property[64];
  (void)snprintf(property, sizeof(property), "\"name\":\"%s\"", name);
  return strstr(feature->feature, property) != NULL;
}

// Names the points a list holds, in the order west, east, as a bit mask.
enum { WEST = 1U << 0U, EAST = 1U << 1U };

// Names the style layers a list's hits came from as a bit mask.
enum { CIRCLES = 1U << 0U, HALOS = 1U << 1U };

static unsigned int named_points(const mln_test_feature_list* list) {
  unsigned int found = 0;
  for (size_t index = 0; index < list->count; index += 1) {
    found |= feature_named(&list->features[index], "west") ? WEST : 0U;
    found |= feature_named(&list->features[index], "east") ? EAST : 0U;
  }
  return found;
}

static unsigned int named_layers(const mln_test_feature_list* list) {
  unsigned int found = 0;
  for (size_t index = 0; index < list->count; index += 1) {
    const char* layer = list->features[index].layer_id;
    found |= strcmp(layer, "circles") == 0 ? CIRCLES : 0U;
    found |= strcmp(layer, "halos") == 0 ? HALOS : 0U;
  }
  return found;
}

static const mln_msg_wire_screen_point crossing_line[] = {
  {.x = 4, .y = 32}, {.x = 60, .y = 32}
};

typedef struct rendered_row {
  const char* label;
  mln_msg_query_geometry geometry;
  const char* layer;
  const char* filter;
  size_t count;
  unsigned int points;
  unsigned int layers;
} rendered_row;

static void rendered_queries_select_by_geometry_layer_and_filter(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  // Three hits in all: both circles, and the east halo.
  render_style(
    runtime, map, MLN_BUFFER_LITERAL(points_style_json), 3, &fixture
  );

  const rendered_row rows[] = {
    {"a point on the east circle hits it in both layers",
     {.kind = MLN_QUERY_GEOMETRY_POINT,
      .data = {.point_value = {.x = 46, .y = 32}}},
     NULL,
     NULL,
     2,
     EAST,
     CIRCLES | HALOS},
    {"a layer ID narrows a hit to that layer",
     {.kind = MLN_QUERY_GEOMETRY_POINT,
      .data = {.point_value = {.x = 46, .y = 32}}},
     "circles",
     NULL,
     1,
     EAST,
     CIRCLES},
    {"a filter keeps the matching feature",
     {.kind = MLN_QUERY_GEOMETRY_BOX,
      .data =
        {.box_value = {.min = {.x = 0, .y = 0}, .max = {.x = 64, .y = 64}}}},
     "circles",
     "[\"==\",[\"get\",\"kind\"],\"a\"]",
     1,
     WEST,
     CIRCLES},
    {"an empty filter is no filter",
     {.kind = MLN_QUERY_GEOMETRY_BOX,
      .data =
        {.box_value = {.min = {.x = 0, .y = 0}, .max = {.x = 64, .y = 64}}}},
     "circles",
     "",
     2,
     WEST | EAST,
     CIRCLES},
    {"a box past every edge is clipped to the viewport",
     {.kind = MLN_QUERY_GEOMETRY_BOX,
      .data =
        {.box_value =
           {.min = {.x = -4096, .y = -4096}, .max = {.x = 4096, .y = 4096}}}},
     "circles",
     NULL,
     2,
     WEST | EAST,
     CIRCLES},
    {"a box with swapped corners is normalized",
     {.kind = MLN_QUERY_GEOMETRY_BOX,
      .data =
        {.box_value = {.min = {.x = 64, .y = 40}, .max = {.x = 36, .y = 24}}}},
     "circles",
     NULL,
     1,
     EAST,
     CIRCLES},
    {"a box beyond the viewport finds nothing",
     {.kind = MLN_QUERY_GEOMETRY_BOX,
      .data =
        {.box_value = {.min = {.x = 100, .y = 0}, .max = {.x = 200, .y = 64}}}},
     NULL,
     NULL,
     0,
     0,
     0},
    {"a line string through both circles hits both",
     {.kind = MLN_QUERY_GEOMETRY_LINE_STRING,
      .data = {.line_string_value = {crossing_line, 2}}},
     "circles",
     NULL,
     2,
     WEST | EAST,
     CIRCLES},
  };
  for (size_t index = 0; index < sizeof(rows) / sizeof(rows[0]); index += 1) {
    const rendered_row* row = &rows[index];
    mln_msg_query_options options = {0};
    const mln_buffer_view layer = row->layer == NULL
                                    ? (mln_buffer_view){0}
                                    : mln_buffer_view_from_cstr(row->layer);
    if (row->layer != NULL) {
      options.layer_ids = (mln_msg_option_vec_string){true, {&layer, 1}};
    }
    if (row->filter != NULL) {
      options.filter =
        (mln_msg_option_json_input){true, mln_json_cstr(row->filter)};
    }
    const mln_test_feature_list list =
      mln_test_style_query_rendered_with(&fixture, &row->geometry, &options);
    MLN_TEST_OK_MESSAGE(list.status, row->label);
    TEST_ASSERT_EQUAL_size_t_MESSAGE(row->count, list.count, row->label);
    TEST_ASSERT_EQUAL_UINT_MESSAGE(
      row->points, named_points(&list), row->label
    );
    TEST_ASSERT_EQUAL_UINT_MESSAGE(
      row->layers, named_layers(&list), row->label
    );
    for (size_t hit = 0; hit < list.count; hit += 1) {
      TEST_ASSERT_EQUAL_STRING_MESSAGE(
        "points", list.features[hit].source_id, row->label
      );
    }
  }

  const mln_test_feature_list source =
    mln_test_style_query_source_with(&fixture, "points", NULL);
  MLN_TEST_OK(source.status);
  TEST_ASSERT_EQUAL_size_t(2, source.count);
  TEST_ASSERT_EQUAL_UINT(WEST | EAST, named_points(&source));
  // A GeoJSON source has no source layers to name.
  for (size_t hit = 0; hit < source.count; hit += 1) {
    TEST_ASSERT_EQUAL_STRING("", source.features[hit].source_layer_id);
  }

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// One MVT tile with two layers, "points" and "labels", each holding one point
// feature at the tile's center: ID 1 in "points" and ID 2 in "labels". Each
// layer is version 2 with extent 4096, and its feature is a MoveTo of (2048,
// 2048), zigzag-encoded.
static const uint8_t two_layer_tile[] = {
  0x1a, 0x1a, 0x78, 0x02, 0x0a, 0x06, 'p',  'o',  'i',  'n',  't',  's',
  0x12, 0x0b, 0x08, 0x01, 0x18, 0x01, 0x22, 0x05, 0x09, 0x80, 0x20, 0x80,
  0x20, 0x28, 0x80, 0x20, 0x1a, 0x1a, 0x78, 0x02, 0x0a, 0x06, 'l',  'a',
  'b',  'e',  'l',  's',  0x12, 0x0b, 0x08, 0x02, 0x18, 0x01, 0x22, 0x05,
  0x09, 0x80, 0x20, 0x80, 0x20, 0x28, 0x80, 0x20,
};

typedef struct query_fetch_state {
  atomic_int fetches;
  _Atomic uint64_t root_request;
} query_fetch_state;

static void hold_root_fetch(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t request;
  const mln_msg_tile_fetch* info = mln_test_tile_fetch(notice, &request);
  if (!info) return;
  query_fetch_state* state = user_data;
  if (info->tile.tile_id.z == 0) {
    const uint64_t previous = atomic_exchange(&state->root_request, request);
    if (previous != MLN_HANDLE_NULL) {
      mln_handle_dispose(previous, NULL);
    }
    atomic_fetch_add(&state->fetches, 1);
  } else {
    mln_handle_dispose(request, NULL);
  }
  mln_test_pulse();
}

typedef struct fetch_wait {
  atomic_int* fetches;
} fetch_wait;

static bool root_fetched(void* context) {
  return atomic_load(((fetch_wait*)context)->fetches) > 0;
}

typedef struct source_count {
  const mln_test_render_fixture* fixture;
} source_count;

static bool both_layers_loaded(void* context) {
  const source_count* wait = context;
  const mln_buffer_view layers[] = {
    MLN_BUFFER_LITERAL("points"), MLN_BUFFER_LITERAL("labels")
  };
  mln_msg_query_options query = {0};
  query.layer_ids = (mln_msg_option_vec_string){true, {layers, 2}};
  const mln_test_feature_list list =
    mln_test_style_query_source_with(wait->fixture, "tiles", &query);
  return list.status == MLN_STATUS_OK && list.count == 2;
}

typedef struct source_row {
  const char* label;
  const char* layers[2];
  size_t layer_count;
  const char* filter;
  size_t count;
  // The ID every hit must carry, or null for any.
  const char* id;
} source_row;

static void source_queries_read_the_named_source_layers(void) {
  query_fetch_state state;
  atomic_init(&state.fetches, 0);
  atomic_init(&state.root_request, MLN_HANDLE_NULL);

  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  builder = mln_test_create_registry_builder(true);
  const mln_msg_tile_source source_options = {
    .name = MLN_BUFFER_LITERAL("test.query-vector"),
    .kind.kind = MLN_TILE_SOURCE_KIND_GEOMETRY
  };
  mln_test_host tiles;
  mln_test_host_open(&tiles, hold_root_fetch, &state);
  MLN_TEST_OK(mln_test_register_tiles(&tiles, builder, source_options));
  registry = mln_test_build_registry(builder);
  mln_handle_dispose(builder, NULL);

  mln_runtime runtime =
    mln_test_create_runtime_with_options((mln_msg_create_runtime){
      .registry = {true, registry},
    });
  mln_handle_dispose(registry, NULL);
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_background_style_json);
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("tiles"),
      MLN_JSON_LITERAL("{\"type\":\"test.query-vector\"}")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = MLN_JSON_LITERAL(
        "{\"id\":\"dots\",\"type\":\"circle\",\"source\":\"tiles\","
        "\"source-layer\":\"points\"}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  fetch_wait fetched = {.fetches = &state.fetches};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, root_fetched, &fetched, "the root tile fetch"
  ));
  const uint64_t req = atomic_exchange(&state.root_request, MLN_HANDLE_NULL);
  TEST_ASSERT_NOT_EQUAL_UINT64(MLN_HANDLE_NULL, req);
  MLN_TEST_OK(mln_test_tile_data(
    req, MLN_TILE_OUTCOME_MVT,
    mln_test_buffer_view(two_layer_tile, sizeof(two_layer_tile))
  ));
  source_count loaded = {.fixture = &fixture};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, both_layers_loaded, &loaded, "both source layers"
  ));

  const source_row rows[] = {
    {"one source layer reads that layer", {"labels"}, 1, NULL, 1, "\"id\":2"},
    {"two source layers read both", {"points", "labels"}, 2, NULL, 2, NULL},
    {"a filter narrows the named layers",
     {"points", "labels"},
     2,
     "[\"==\",[\"id\"],1]",
     1,
     "\"id\":1"},
    {"an empty filter is no filter", {"points", "labels"}, 2, "", 2, NULL},
  };
  for (size_t index = 0; index < sizeof(rows) / sizeof(rows[0]); index += 1) {
    const source_row* row = &rows[index];
    mln_msg_query_options query = {0};
    mln_buffer_view layers[2] = {0};
    for (size_t layer = 0; layer < row->layer_count; layer += 1) {
      layers[layer] = mln_buffer_view_from_cstr(row->layers[layer]);
    }
    if (row->layer_count != 0) {
      query.layer_ids =
        (mln_msg_option_vec_string){true, {layers, row->layer_count}};
    }
    if (row->filter != NULL) {
      query.filter =
        (mln_msg_option_json_input){true, mln_json_cstr(row->filter)};
    }
    const mln_test_feature_list list =
      mln_test_style_query_source_with(&fixture, "tiles", &query);
    MLN_TEST_OK_MESSAGE(list.status, row->label);
    TEST_ASSERT_EQUAL_size_t_MESSAGE(row->count, list.count, row->label);
    for (size_t hit = 0; hit < list.count; hit += 1) {
      const mln_test_feature* feature = &list.features[hit];
      if (row->id != NULL) {
        TEST_ASSERT_NOT_NULL_MESSAGE(
          strstr(feature->feature, row->id), row->label
        );
      }
      const bool in_points = strstr(feature->feature, "\"id\":1") != NULL;
      TEST_ASSERT_EQUAL_STRING_MESSAGE(
        in_points ? "points" : "labels", feature->source_layer_id, row->label
      );
    }
  }

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&tiles);
}

// Three points close enough to form one cluster at every zoom level up to the
// cluster max zoom, 5, drawn only as their cluster. "empty" clusters no
// points, "plain" doesn't cluster, and "tiles" isn't a GeoJSON source; no
// layer draws them.
#define CLUSTERED_SOURCE_JSON                                               \
  "{\"type\":\"geojson\",\"cluster\":true,\"clusterRadius\":50,"            \
  "\"clusterMaxZoom\":5,\"data\":{\"type\":\"FeatureCollection\","          \
  "\"features\":["                                                          \
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"one\"},\"geometry\":"   \
  "{\"type\":\"Point\",\"coordinates\":[0,0]}},"                            \
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"two\"},\"geometry\":"   \
  "{\"type\":\"Point\",\"coordinates\":[0.001,0.001]}},"                    \
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"three\"},\"geometry\":" \
  "{\"type\":\"Point\",\"coordinates\":[0.002,0.002]}}]}}"
#define CLUSTER_LAYER_JSON                                             \
  "{\"id\":\"clusters\",\"type\":\"circle\",\"source\":\"clustered\"," \
  "\"filter\":[\"has\",\"point_count\"],\"paint\":{\"circle-radius\":8}}"
static const char cluster_style_json[] =
  "{\"version\":8,\"sources\":{\"clustered\":" CLUSTERED_SOURCE_JSON
  ","
  "\"empty\":{\"type\":\"geojson\",\"cluster\":true,\"data\":"
  "{\"type\":\"FeatureCollection\",\"features\":[]}},"
  "\"plain\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"FeatureCollection\",\"features\":[]}},"
  "\"tiles\":{\"type\":\"vector\","
  "\"tiles\":[\"fixture://tiles/{z}/{x}/{y}.mvt\"]}},"
  "\"layers\":[" CLUSTER_LAYER_JSON "]}";

static size_t count_features(const char* collection) {
  size_t count = 0;
  for (const char* cursor = strstr(collection, "\"type\":\"Feature\"");
       cursor != NULL; cursor = strstr(cursor + 1, "\"type\":\"Feature\"")) {
    count += 1;
  }
  return count;
}

// Parses the cluster_id property of a queried cluster.
static uint32_t cluster_id_of(const char* feature) {
  const char* property = strstr(feature, "\"cluster_id\":");
  TEST_ASSERT_NOT_NULL_MESSAGE(property, feature);
  const char* digits = property + strlen("\"cluster_id\":");
  char* end = NULL;
  const unsigned long long id = strtoull(digits, &end, 10);
  TEST_ASSERT_TRUE_MESSAGE(
    end != digits && (*end == ',' || *end == '}'), feature
  );
  TEST_ASSERT_TRUE_MESSAGE(id <= UINT32_MAX, feature);
  return (uint32_t)id;
}

static mln_status cluster_collection(
  const mln_test_render_fixture* fixture, mln_msg_cluster_query input,
  char* out, size_t capacity
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_cluster_features(
    &rpc.client, fixture->map, input, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  const mln_status status = mln_test_render_rpc_wait(fixture, &rpc);
  if (status == MLN_STATUS_OK) {
    mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
    mln_buffer_view result;
    TEST_ASSERT_TRUE(mln_wire_read_string(&reader, &result));
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
    TEST_ASSERT_LESS_THAN_size_t(capacity, result.size);
    memcpy(out, result.data, result.size);
    out[result.size] = 0;
    TEST_ASSERT_NOT_NULL_MESSAGE(strstr(out, "\"FeatureCollection\""), out);
  }
  mln_test_rpc_close(&rpc);
  return status;
}

static mln_status cluster_children(
  const mln_test_render_fixture* fixture, const char* source_id,
  uint32_t cluster_id, char* out, size_t capacity
) {
  const mln_msg_cluster_query input = {
    .cluster = {mln_buffer_view_from_cstr(source_id), cluster_id}
  };
  return cluster_collection(fixture, input, out, capacity);
}

static mln_status cluster_leaves(
  const mln_test_render_fixture* fixture, const char* source_id,
  uint32_t cluster_id, uint32_t limit, uint32_t offset, char* out,
  size_t capacity
) {
  const mln_msg_cluster_query input = {
    .cluster = {mln_buffer_view_from_cstr(source_id), cluster_id},
    .leaves = {true, {limit, offset}}
  };
  return cluster_collection(fixture, input, out, capacity);
}

static mln_status cluster_expansion_zoom(
  const mln_test_render_fixture* fixture, const char* source_id,
  uint32_t cluster_id, uint32_t* out_zoom
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_cluster cluster = {
    mln_buffer_view_from_cstr(source_id), cluster_id
  };
  MLN_TEST_OK(mln_rpc_cluster_expansion_zoom(
    &rpc.client, fixture->map, cluster, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  const mln_status status = mln_test_render_rpc_wait(fixture, &rpc);
  if (status == MLN_STATUS_OK) {
    mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
    TEST_ASSERT_TRUE(mln_wire_read_u32(&reader, out_zoom));
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
  }
  mln_test_rpc_close(&rpc);
  return status;
}

// Names the original points a collection holds, in the order one, two, three,
// as a bit mask.
enum { ONE = 1U << 0U, TWO = 1U << 1U, THREE = 1U << 2U };

static unsigned int leaf_names(const char* collection) {
  static const char* const names[] = {
    "\"name\":\"one\"", "\"name\":\"two\"", "\"name\":\"three\""
  };
  unsigned int found = 0;
  for (size_t index = 0; index < 3; index += 1) {
    if (strstr(collection, names[index]) != NULL) found |= 1U << index;
  }
  return found;
}

typedef struct leaves_row {
  const char* label;
  uint32_t limit;
  uint32_t offset;
  size_t features;
} leaves_row;

typedef struct cluster_failure_row {
  const char* label;
  const char* source_id;
  uint32_t cluster_id;
  mln_status expected;
} cluster_failure_row;

static void cluster_queries_read_a_clustered_source(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  render_style(
    runtime, map, MLN_BUFFER_LITERAL(cluster_style_json), 1, &fixture
  );
  const mln_test_feature_list clusters =
    mln_test_style_query_rendered(&fixture);
  TEST_ASSERT_EQUAL_size_t(1, clusters.count);
  const char* cluster = clusters.features[0].feature;
  TEST_ASSERT_NOT_NULL_MESSAGE(strstr(cluster, "\"point_count\":3"), cluster);
  const uint32_t id = cluster_id_of(cluster);

  // The cluster formed at the cluster max zoom, 5, and keeps its ID at the
  // zooms below, where it takes no more points, so its children are the three
  // points.
  static char result[4096];
  MLN_TEST_OK(
    cluster_children(&fixture, "clustered", id, result, sizeof(result))
  );
  TEST_ASSERT_EQUAL_size_t_MESSAGE(3, count_features(result), result);
  TEST_ASSERT_EQUAL_UINT(ONE | TWO | THREE, leaf_names(result));

  const leaves_row leaves[] = {
    {"every leaf", 10, 0, 3},
    {"a limit bounds the leaves", 2, 0, 2},
    {"an offset skips leaves", 2, 2, 1},
    {"a limit of 0 gives no leaves", 0, 0, 0},
  };
  for (size_t index = 0; index < sizeof(leaves) / sizeof(leaves[0]);
       index += 1) {
    const leaves_row* row = &leaves[index];
    MLN_TEST_OK_MESSAGE(
      cluster_leaves(
        &fixture, "clustered", id, row->limit, row->offset, result,
        sizeof(result)
      ),
      row->label
    );
    TEST_ASSERT_EQUAL_size_t_MESSAGE(
      row->features, count_features(result), row->label
    );
  }

  // The leaves are the original points, and two pages cover each one once.
  MLN_TEST_OK(
    cluster_leaves(&fixture, "clustered", id, 10, 0, result, sizeof(result))
  );
  TEST_ASSERT_EQUAL_UINT(ONE | TWO | THREE, leaf_names(result));
  TEST_ASSERT_NULL_MESSAGE(strstr(result, "point_count"), result);
  MLN_TEST_OK(
    cluster_leaves(&fixture, "clustered", id, 2, 0, result, sizeof(result))
  );
  const unsigned int first_page = leaf_names(result);
  MLN_TEST_OK(
    cluster_leaves(&fixture, "clustered", id, 2, 2, result, sizeof(result))
  );
  const unsigned int second_page = leaf_names(result);
  TEST_ASSERT_EQUAL_UINT(0, first_page & second_page);
  TEST_ASSERT_EQUAL_UINT(ONE | TWO | THREE, first_page | second_page);

  // The points stay one cluster through the cluster max zoom, 5, and show
  // apart one level closer.
  uint32_t zoom = 0;
  MLN_TEST_OK(cluster_expansion_zoom(&fixture, "clustered", id, &zoom));
  TEST_ASSERT_EQUAL_UINT32(6, zoom);

  // A cluster ID's low five bits hold its zoom level plus one, so 0 and an ID
  // whose zoom lies beyond the source's cluster max zoom name no cluster.
  const cluster_failure_row failures[] = {
    {"a missing source", "missing", id, MLN_STATUS_NOT_FOUND},
    {"a GeoJSON source that doesn't cluster", "plain", id,
     MLN_STATUS_INVALID_ARGUMENT},
    {"a source that isn't GeoJSON", "tiles", id, MLN_STATUS_INVALID_ARGUMENT},
    {"a clustered source with no points", "empty", id, MLN_STATUS_NOT_FOUND},
    {"cluster ID 0", "clustered", 0, MLN_STATUS_NOT_FOUND},
    {"an ID past the source's clusters", "clustered",
     (id & UINT32_C(0x1F)) | (UINT32_C(0x7FFFFFF) << 5), MLN_STATUS_NOT_FOUND},
    {"an ID beyond the cluster max zoom", "clustered",
     (id & ~UINT32_C(0x1F)) | UINT32_C(0x1F), MLN_STATUS_NOT_FOUND},
  };
  for (size_t index = 0; index < sizeof(failures) / sizeof(failures[0]);
       index += 1) {
    const cluster_failure_row* row = &failures[index];
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      row->expected,
      cluster_children(
        &fixture, row->source_id, row->cluster_id, result, sizeof(result)
      ),
      row->label
    );
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      row->expected,
      cluster_leaves(
        &fixture, row->source_id, row->cluster_id, 10, 0, result, sizeof(result)
      ),
      row->label
    );
    TEST_ASSERT_EQUAL_INT_MESSAGE(
      row->expected,
      cluster_expansion_zoom(&fixture, row->source_id, row->cluster_id, &zoom),
      row->label
    );
  }

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The vector tile that a static map's still image waits on, which the
// provider holds.
static const char held_tile_url[] = "custom://held/0/0/0.pbf";
static const mln_test_provided_resource held_tile[] = {
  {.url = held_tile_url, .held = true},
};

// Two of the three points, which form one cluster as the three do.
static const char two_point_source_json[] =
  "{\"type\":\"geojson\",\"cluster\":true,\"clusterRadius\":50,"
  "\"clusterMaxZoom\":5,\"data\":{\"type\":\"FeatureCollection\","
  "\"features\":["
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"one\"},\"geometry\":"
  "{\"type\":\"Point\",\"coordinates\":[0,0]}},"
  "{\"type\":\"Feature\",\"properties\":{\"name\":\"two\"},\"geometry\":"
  "{\"type\":\"Point\",\"coordinates\":[0.001,0.001]}}]}}";

typedef struct two_point_cluster {
  const mln_test_render_fixture* fixture;
  mln_test_provider* provider;
  char feature[512];
} two_point_cluster;

// Whether the renderer has asked for the held tile, so it has started
// rendering the new style, and a source query finds the two-point cluster.
static bool two_point_cluster_found(void* context) {
  two_point_cluster* wait = context;
  if (mln_test_provider_requests(wait->provider, held_tile_url) < 1) {
    return false;
  }
  const mln_test_feature_list list =
    mln_test_style_query_source(wait->fixture, "clustered", NULL);
  for (size_t index = 0; index < list.count; index += 1) {
    const char* feature = list.features[index].feature;
    if (strstr(feature, "\"point_count\":2") != NULL) {
      (void)snprintf(wait->feature, sizeof(wait->feature), "%s", feature);
      return true;
    }
  }
  return false;
}

// Cluster queries read the source of the session's most recent render
// attempt, not the last frame it completed. A static map renders only once
// everything it loads has arrived, so while a tile is held, an attempt holds a
// source that no frame has drawn. The test replaces the source rather than
// its data, so the new source's tiles hold only the new data.
static void cluster_queries_read_the_most_recent_render_attempt(void) {
  mln_test_provider* provider = mln_test_provider_create(held_tile, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent =
    (mln_msg_logical_extent){.width = 64, .height = 64, .scale_factor = 1.0};
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{\"clustered\":" CLUSTERED_SOURCE_JSON
           "},\"layers\":[" CLUSTER_LAYER_JSON "]}"
         )
  );
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  static char result[4096];
  // A static map renders nothing until a still image asks for it.
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_NOT_FOUND,
    cluster_leaves(&fixture, "clustered", 1, 10, 0, result, sizeof(result))
  );
  MLN_TEST_OK(mln_test_render_still_image(&fixture, map));

  // Replace the three points with two, and add a source whose tile is held,
  // so the next still image's render attempts never complete a frame.
  MLN_TEST_RPC_OK(mln_rpc_remove_style_layer(
    &rpc.client, map, MLN_BUFFER_LITERAL("clusters"), rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
    &rpc.client, map, MLN_BUFFER_LITERAL("clustered"), rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("clustered"), MLN_JSON_LITERAL(two_point_source_json)
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){.json = MLN_JSON_LITERAL(CLUSTER_LAYER_JSON)},
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("held"),
      MLN_JSON_LITERAL(
        "{\"type\":\"vector\",\"tiles\":[\"custom://held/{z}/{x}/{y}.pbf\"],"
        "\"minzoom\":0,\"maxzoom\":0}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = MLN_JSON_LITERAL(
        "{\"id\":\"fill\",\"type\":\"fill\",\"source\":\"held\","
        "\"source-layer\":\"any\"}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  mln_test_rpc still = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_request_still_image(&still.client, map, still.mailbox, 1, NULL)
  );
  two_point_cluster wait = {.fixture = &fixture, .provider = provider};
  MLN_TEST_OK(mln_test_render_step_until(
    &fixture, two_point_cluster_found, &wait, mln_test_deadline_default(),
    "a source query's two-point cluster"
  ));
  TEST_ASSERT_FALSE(mln_test_rpc_received(&still));

  // The cluster that the new source's tiles hold traverses to its own two
  // points.
  const uint32_t id = cluster_id_of(wait.feature);
  MLN_TEST_OK(
    cluster_leaves(&fixture, "clustered", id, 10, 0, result, sizeof(result))
  );
  TEST_ASSERT_EQUAL_size_t_MESSAGE(2, count_features(result), result);
  TEST_ASSERT_EQUAL_UINT(ONE | TWO, leaf_names(result));
  MLN_TEST_OK(
    cluster_children(&fixture, "clustered", id, result, sizeof(result))
  );
  TEST_ASSERT_EQUAL_UINT(ONE | TWO, leaf_names(result));

  const mln_test_provider_request* request =
    mln_test_provider_request_at(provider, held_tile_url, 0);
  TEST_ASSERT_NOT_NULL(request);
  const mln_test_response empty = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
  };
  mln_test_request_answer(request->handle, &empty);
  MLN_TEST_OK(mln_test_render_pending_still_image(&fixture, &still));
  mln_test_rpc_close(&still);

  // A detached session has no renderer to read.
  MLN_TEST_OK(mln_test_map_detach_target(fixture.map));
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_cluster_query input = {
    .cluster = {MLN_BUFFER_LITERAL("clustered"), id}, .leaves = {true, {10, 0}}
  };
  MLN_TEST_STATUS(
    MLN_STATUS_INVALID_STATE,
    mln_rpc_cluster_features(
      &rpc.client, fixture.map, input, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
    )
  );
  mln_test_rpc_close(&rpc);
  TEST_ASSERT_NOT_NULL(strstr(mln_test_last_error(), "not attached"));

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static void malformed_queries_are_rejected_at_submission(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_rendered_query invalid[] = {
    {.geometry.kind = 99},
    {.geometry =
       {.kind = MLN_QUERY_GEOMETRY_POINT, .data.point_value = {NAN, 1}}},
    {.geometry.kind = MLN_QUERY_GEOMETRY_LINE_STRING},
    {.geometry =
       {.kind = MLN_QUERY_GEOMETRY_LINE_STRING,
        .data.line_string_value = {NULL, 1}}},
    {.options.layer_ids = {true, {NULL, 1}}},
    {.options.filter = {true, MLN_JSON_LITERAL("[")}},
    {.options.filter = {true, MLN_JSON_LITERAL("[\"not-a-filter\"]")}},
  };
  for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); ++i) {
    MLN_TEST_INVALID(mln_rpc_query_rendered_features(
      &rpc.client, map, invalid[i], rpc.mailbox, 1, NULL
    ));
  }
  const mln_msg_source_query empty = {0};
  MLN_TEST_INVALID(
    mln_rpc_query_source_features(&rpc.client, map, empty, rpc.mailbox, 1, NULL)
  );
  const mln_msg_source_query bad_filter = {
    .source_id = MLN_BUFFER_LITERAL("points"),
    .options.filter = {true, MLN_JSON_LITERAL("[")}
  };
  MLN_TEST_INVALID(mln_rpc_query_source_features(
    &rpc.client, map, bad_filter, rpc.mailbox, 1, NULL
  ));
  mln_msg_cluster_query cluster = {0};
  MLN_TEST_INVALID(
    mln_rpc_cluster_features(&rpc.client, map, cluster, rpc.mailbox, 1, NULL)
  );
  cluster.leaves.present = true;
  MLN_TEST_INVALID(
    mln_rpc_cluster_features(&rpc.client, map, cluster, rpc.mailbox, 1, NULL)
  );
  MLN_TEST_INVALID(mln_rpc_cluster_expansion_zoom(
    &rpc.client, map, cluster.cluster, rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_close(&rpc);

  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, mln_test_style_render_frame(&fixture)
  );
  const mln_test_feature_list list = mln_test_style_query_rendered(&fixture);
  MLN_TEST_OK(list.status);
  TEST_ASSERT_EQUAL_size_t(0, list.count);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(rendered_queries_select_by_geometry_layer_and_filter);
  RUN_TEST(source_queries_read_the_named_source_layers);
  RUN_TEST(cluster_queries_read_a_clustered_source);
  RUN_TEST(cluster_queries_read_the_most_recent_render_attempt);
  RUN_TEST(malformed_queries_are_rejected_at_submission);
}
