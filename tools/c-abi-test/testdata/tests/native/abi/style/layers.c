// Style layers and their source bindings.

#include <math.h>

#include "support/style.h"
#include "support/test_support.h"

static void add_source(mln_map map, const char* id) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      mln_buffer_view_from_cstr(id),
      MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));
}

static void add_layer(mln_map map, const char* json, const char* before) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = mln_json_cstr(json),
      .before = mln_test_optional_string(mln_buffer_view_from_cstr(before))
    },
    rpc.mailbox, 1, NULL
  ));
}

static void add_dem_source(mln_map map, const char* id) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      mln_buffer_view_from_cstr(id), MLN_JSON_LITERAL(
                                       "{\"type\":\"raster-dem\",\"tiles\":["
                                       "\"fixture://dem/{z}/{x}/{y}.png\"]}"
                                     )
    },
    rpc.mailbox, 1, NULL
  ));
}

// The listed layer named `id`; `found` reports whether the style has it.
typedef struct layer_probe {
  bool found;
  mln_test_style_entry info;
} layer_probe;

static layer_probe find_layer(mln_map map, const char* id) {
  const mln_test_style_list layers = mln_test_style_list_layers(map);
  MLN_TEST_OK(layers.status);
  layer_probe probe = {0};
  for (size_t index = 0; index < layers.count; index += 1) {
    if (strcmp(layers.entries[index].id, id) == 0) {
      probe.found = true;
      probe.info = layers.entries[index];
    }
  }
  return probe;
}

static void a_listed_layer_reports_scalars_and_carries_the_source_ids(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  TEST_ASSERT_FALSE(find_layer(map, "missing-layer").found);

  add_source(map, "info-source");
  add_layer(
    map,
    "{\"id\":\"info-layer\",\"type\":\"circle\",\"source\":\"info-source\"}", ""
  );
  layer_probe probe = find_layer(map, "info-layer");
  TEST_ASSERT_TRUE(probe.found);
  TEST_ASSERT_EQUAL_STRING("info-layer", probe.info.id);
  TEST_ASSERT_EQUAL_STRING("circle", probe.info.type);
  TEST_ASSERT_TRUE(probe.info.visible);
  TEST_ASSERT_EQUAL_STRING("info-source", probe.info.source_id);
  TEST_ASSERT_EQUAL_STRING("", probe.info.source_layer);
  TEST_ASSERT_EQUAL_DOUBLE(-INFINITY, probe.info.min_zoom);
  TEST_ASSERT_EQUAL_DOUBLE(INFINITY, probe.info.max_zoom);

  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("info-layer"), MLN_BUFFER_LITERAL("minzoom"),
      MLN_JSON_LITERAL("3.0")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("info-layer"), MLN_BUFFER_LITERAL("maxzoom"),
      MLN_JSON_LITERAL("12.0")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("info-layer"), MLN_BUFFER_LITERAL("visibility"),
      MLN_JSON_LITERAL("\"none\"")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("info-layer"), MLN_BUFFER_LITERAL("source-layer"),
      MLN_JSON_LITERAL("\"roads\"")
    },
    rpc.mailbox, 1, NULL
  ));
  probe = find_layer(map, "info-layer");
  TEST_ASSERT_TRUE(probe.found);
  TEST_ASSERT_EQUAL_DOUBLE(3.0, probe.info.min_zoom);
  TEST_ASSERT_EQUAL_DOUBLE(12.0, probe.info.max_zoom);
  TEST_ASSERT_FALSE(probe.info.visible);
  TEST_ASSERT_EQUAL_STRING("roads", probe.info.source_layer);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Reads one layer property, filter, or JSON copy, or "" when it is undefined.
static mln_status read_layer_property(
  mln_map map, const char* layer, const char* name, char* out, size_t capacity
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_layer_property(
    &rpc.client, map,
    (mln_msg_layer_property){
      mln_buffer_view_from_cstr(layer), mln_buffer_view_from_cstr(name)
    },
    rpc.mailbox, 1, NULL
  ));
  return mln_test_rpc_text(&rpc, out, capacity, NULL);
}

static mln_status read_layer_filter(
  mln_map map, const char* layer, char* out, size_t capacity
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_layer_property(
    &rpc.client, map,
    (mln_msg_layer_property){
      mln_buffer_view_from_cstr(layer), MLN_BUFFER_LITERAL("filter")
    },
    rpc.mailbox, 1, NULL
  ));
  return mln_test_rpc_text(&rpc, out, capacity, NULL);
}

#define EXPECT_LAYER_PROPERTY(expected, map, layer, name)             \
  do {                                                                \
    char property_json[256];                                          \
    TEST_ASSERT_EQUAL_INT(                                            \
      MLN_STATUS_OK,                                                  \
      read_layer_property((map), (layer), (name), property_json, 256) \
    );                                                                \
    TEST_ASSERT_EQUAL_STRING((expected), property_json);              \
  } while (false)

static void collision_groups_require_an_experimental_registry(void) {
  const char* layer =
    "{\"id\":\"labels\",\"type\":\"symbol\",\"source\":\"points\"}";
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_source(map, "points");
  add_layer(map, layer, "");
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "experimental",
    mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("labels"),
        MLN_BUFFER_LITERAL("org.maplibre.mlnrs:symbol-collision-groups"),
        MLN_JSON_LITERAL("[\"pins\"]")
      },
      rpc.mailbox, 1, NULL
    )
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);

  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  builder = mln_test_create_registry_builder(true);
  MLN_TEST_RPC_DISCARD(
    mln_rpc_enable_experimental_style(&client, builder, NULL)
  );
  registry = mln_test_build_registry(builder);
  mln_handle_dispose(builder, NULL);
  runtime = mln_test_create_runtime_with_options((mln_msg_create_runtime){
    .registry = {true, registry},
  });
  mln_handle_dispose(registry, NULL);
  map = mln_test_create_styled_map(runtime);
  add_source(map, "points");
  add_layer(map, layer, "");
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("labels"),
      MLN_BUFFER_LITERAL("org.maplibre.mlnrs:symbol-collision-groups"),
      MLN_JSON_LITERAL("[\"pins\"]")
    },
    rpc.mailbox, 1, NULL
  ));
  EXPECT_LAYER_PROPERTY(
    "[\"pins\"]", map, "labels", "org.maplibre.mlnrs:symbol-collision-groups"
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void layer_properties_and_filters_round_trip_through_json(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_source(map, "points");
  add_layer(
    map, "{\"id\":\"dots\",\"type\":\"circle\",\"source\":\"points\"}", ""
  );

  EXPECT_LAYER_PROPERTY("", map, "dots", "circle-radius");
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("circle-radius"),
      MLN_JSON_LITERAL("4")
    },
    rpc.mailbox, 1, NULL
  ));
  EXPECT_LAYER_PROPERTY("4.0", map, "dots", "circle-radius");
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("circle-color"),
      MLN_JSON_LITERAL("\"#ff0000\"")
    },
    rpc.mailbox, 1, NULL
  ));
  EXPECT_LAYER_PROPERTY("\"rgba(255,0,0,1)\"", map, "dots", "circle-color");

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "property \"fill-color\" of layer \"dots\"",
    mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("fill-color"),
        MLN_JSON_LITERAL("\"#00ff00\"")
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT,
    "property \"circle-radius\" of layer \"dots\" is not valid JSON",
    mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("circle-radius"),
        MLN_JSON_LITERAL("{\"radius\":")
      },
      rpc.mailbox, 1, NULL
    )
  );
  EXPECT_LAYER_PROPERTY("4.0", map, "dots", "circle-radius");
  EXPECT_LAYER_PROPERTY("", map, "dots", "fill-color");

  char filter[256];
  MLN_TEST_OK(read_layer_filter(map, "dots", filter, sizeof(filter)));
  TEST_ASSERT_EQUAL_STRING("", filter);
  const mln_buffer_view kind_filter =
    MLN_BUFFER_LITERAL("[\"==\",[\"get\",\"kind\"],\"park\"]");
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("filter"), mln_json_text(kind_filter)
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_OK(read_layer_filter(map, "dots", filter, sizeof(filter)));
  TEST_ASSERT_EQUAL_STRING("[\"==\",[\"get\",\"kind\"],\"park\"]", filter);
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("filter"),
      MLN_JSON_LITERAL("null")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_OK(read_layer_filter(map, "dots", filter, sizeof(filter)));
  TEST_ASSERT_EQUAL_STRING("", filter);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static mln_status read_layer_json(
  mln_map map, const char* layer, char* out, size_t capacity, bool* found
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_layer_json(
    &rpc.client, map, mln_buffer_view_from_cstr(layer), rpc.mailbox, 1, NULL
  ));
  return mln_test_rpc_text(&rpc, out, capacity, found);
}

static void root_properties_match_serialization_and_null_resets_zoom(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_source(map, "points");
  add_layer(
    map, "{\"id\":\"dots\",\"type\":\"circle\",\"source\":\"points\"}", ""
  );
  EXPECT_LAYER_PROPERTY("\"points\"", map, "dots", "source");
  EXPECT_LAYER_PROPERTY("", map, "dots", "source-layer");
  EXPECT_LAYER_PROPERTY("", map, "dots", "minzoom");
  EXPECT_LAYER_PROPERTY("", map, "dots", "maxzoom");

  static const char* zoom_names[] = {"minzoom", "maxzoom"};
  for (size_t index = 0; index < 2; index += 1) {
    MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("dots"),
        mln_buffer_view_from_cstr(zoom_names[index]), MLN_JSON_LITERAL("4.5")
      },
      rpc.mailbox, 1, NULL
    ));
    EXPECT_LAYER_PROPERTY("4.5", map, "dots", zoom_names[index]);
    MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("dots"),
        mln_buffer_view_from_cstr(zoom_names[index]), MLN_JSON_LITERAL("null")
      },
      rpc.mailbox, 1, NULL
    ));
    EXPECT_LAYER_PROPERTY("", map, "dots", zoom_names[index]);
  }
  const layer_probe probe = find_layer(map, "dots");
  TEST_ASSERT_EQUAL_DOUBLE(-INFINITY, probe.info.min_zoom);
  TEST_ASSERT_EQUAL_DOUBLE(INFINITY, probe.info.max_zoom);
  char json[512];
  bool found = false;
  MLN_TEST_OK(read_layer_json(map, "dots", json, sizeof(json), &found));
  TEST_ASSERT_TRUE(found);
  TEST_ASSERT_NULL(strstr(json, "minzoom"));
  TEST_ASSERT_NULL(strstr(json, "maxzoom"));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void layer_json_serializes_the_current_layer(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_layer(
    map,
    "{\"id\":\"paper\",\"type\":\"background\",\"paint\":{"
    "\"background-color\":\"#ff0000\"}}",
    ""
  );
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("paper"), MLN_BUFFER_LITERAL("minzoom"),
      MLN_JSON_LITERAL("2.0")
    },
    rpc.mailbox, 1, NULL
  ));

  char json[512];
  bool found = false;
  MLN_TEST_OK(read_layer_json(map, "paper", json, sizeof(json), &found));
  TEST_ASSERT_TRUE(found);
  TEST_ASSERT_NOT_NULL(strstr(json, "\"id\":\"paper\""));
  TEST_ASSERT_NOT_NULL(strstr(json, "\"type\":\"background\""));
  TEST_ASSERT_NOT_NULL(
    strstr(json, "\"background-color\":\"rgba(255,0,0,1)\"")
  );
  TEST_ASSERT_NOT_NULL(strstr(json, "\"minzoom\":2.0"));

  MLN_TEST_RPC_OK(mln_rpc_remove_style_layer(
    &rpc.client, map, MLN_BUFFER_LITERAL("paper"), rpc.mailbox, 1, NULL
  ));
  add_layer(map, json, "");
  char again[512];
  MLN_TEST_OK(read_layer_json(map, "paper", again, sizeof(again), &found));
  TEST_ASSERT_EQUAL_STRING(json, again);

  MLN_TEST_OK(read_layer_json(map, "missing", json, sizeof(json), &found));
  TEST_ASSERT_FALSE(found);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void move_layer(mln_map map, const char* layer, const char* before) {
  MLN_TEST_RPC_OK(mln_rpc_move_style_layer(
    &rpc.client, map,
    (mln_msg_move_layer){
      .layer_id = mln_buffer_view_from_cstr(layer),
      .before = mln_test_optional_string(mln_buffer_view_from_cstr(before))
    },
    rpc.mailbox, 1, NULL
  ));
}

static void layers_list_in_style_order_after_moves(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_source(map, "points");
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("tiles"),
      MLN_JSON_LITERAL(
        "{\"type\":\"vector\",\"tiles\":[\"fixture://dem/{z}/{x}/{y}.png\"]}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  add_layer(map, "{\"id\":\"paper\",\"type\":\"background\"}", "");
  add_layer(
    map, "{\"id\":\"dots\",\"type\":\"circle\",\"source\":\"points\"}", ""
  );
  add_layer(
    map,
    "{\"id\":\"roads\",\"type\":\"line\",\"source\":\"tiles\","
    "\"source-layer\":\"transportation\"}",
    ""
  );
  // Insert the roads under everything, then lift the paper to the top.
  move_layer(map, "roads", "paper");
  move_layer(map, "paper", "");
  // Moving a layer before itself leaves the order alone.
  move_layer(map, "dots", "dots");

  const mln_test_style_list layers = mln_test_style_list_layers(map);
  MLN_TEST_OK(layers.status);
  TEST_ASSERT_EQUAL_size_t(3, layers.count);
  TEST_ASSERT_EQUAL_STRING("roads", layers.entries[0].id);
  TEST_ASSERT_EQUAL_STRING("line", layers.entries[0].type);
  TEST_ASSERT_EQUAL_STRING("tiles", layers.entries[0].source_id);
  TEST_ASSERT_EQUAL_STRING("transportation", layers.entries[0].source_layer);
  TEST_ASSERT_EQUAL_STRING("dots", layers.entries[1].id);
  TEST_ASSERT_EQUAL_STRING("circle", layers.entries[1].type);
  TEST_ASSERT_EQUAL_STRING("points", layers.entries[1].source_id);
  TEST_ASSERT_EQUAL_STRING("", layers.entries[1].source_layer);
  TEST_ASSERT_EQUAL_STRING("paper", layers.entries[2].id);
  TEST_ASSERT_EQUAL_STRING("background", layers.entries[2].type);
  TEST_ASSERT_EQUAL_STRING("", layers.entries[2].source_id);
  TEST_ASSERT_EQUAL_STRING("", layers.entries[2].source_layer);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void source_bindings_change_only_on_layers_that_take_a_source(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_source(map, "points");
  add_layer(
    map, "{\"id\":\"dots\",\"type\":\"circle\",\"source\":\"points\"}", ""
  );
  add_layer(map, "{\"id\":\"paper\",\"type\":\"background\"}", "");

  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("source"),
      MLN_JSON_LITERAL("\"not-yet-added\"")
    },
    rpc.mailbox, 1, NULL
  ));
  layer_probe probe = find_layer(map, "dots");
  TEST_ASSERT_EQUAL_STRING("not-yet-added", probe.info.source_id);
  EXPECT_LAYER_PROPERTY("\"not-yet-added\"", map, "dots", "source");
  TEST_ASSERT_EQUAL_STRING("", probe.info.source_layer);
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("source-layer"),
      MLN_JSON_LITERAL("\"pois\"")
    },
    rpc.mailbox, 1, NULL
  ));
  probe = find_layer(map, "dots");
  TEST_ASSERT_EQUAL_STRING("pois", probe.info.source_layer);
  EXPECT_LAYER_PROPERTY("\"pois\"", map, "dots", "source-layer");
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("dots"), MLN_BUFFER_LITERAL("source-layer"),
      MLN_JSON_LITERAL("\"\"")
    },
    rpc.mailbox, 1, NULL
  ));
  probe = find_layer(map, "dots");
  TEST_ASSERT_EQUAL_STRING("", probe.info.source_layer);
  EXPECT_LAYER_PROPERTY("", map, "dots", "source-layer");

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT,
    "background layer \"paper\" does not take a source",
    mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("paper"), MLN_BUFFER_LITERAL("source"),
        MLN_JSON_LITERAL("\"points\"")
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT,
    "background layer \"paper\" does not take a source-layer",
    mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        MLN_BUFFER_LITERAL("paper"), MLN_BUFFER_LITERAL("source-layer"),
        MLN_JSON_LITERAL("\"pois\"")
      },
      rpc.mailbox, 1, NULL
    )
  );
  probe = find_layer(map, "paper");
  TEST_ASSERT_EQUAL_STRING("", probe.info.source_id);
  EXPECT_LAYER_PROPERTY("", map, "paper", "source");
  EXPECT_LAYER_PROPERTY("", map, "paper", "source-layer");

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// A hillshade layer requires a raster DEM source, and a circle layer cannot
// draw one.
static void a_layer_requires_a_source_that_supports_its_type(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  add_dem_source(map, "dem");
  add_source(map, "points");

  const mln_json_value hillshade = MLN_JSON_LITERAL(
    "{\"id\":\"hillshade\",\"type\":\"hillshade\",\"source\":\"dem\"}"
  );
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map, (mln_msg_add_layer){.json = hillshade}, rpc.mailbox, 1,
    NULL
  ));
  const layer_probe probe = find_layer(map, "hillshade");
  TEST_ASSERT_EQUAL_STRING("hillshade", probe.info.type);
  TEST_ASSERT_EQUAL_STRING("dem", probe.info.source_id);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_ALREADY_EXISTS, "layer \"hillshade\" already exists",
    mln_rpc_add_style_layer(
      &rpc.client, map, (mln_msg_add_layer){.json = hillshade}, rpc.mailbox, 1,
      NULL
    )
  );

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT,
    "source \"points\" does not support hillshade layer \"on-points\"",
    mln_rpc_add_style_layer(
      &rpc.client, map,
      (mln_msg_add_layer){
        .json = MLN_JSON_LITERAL(
          "{\"id\":\"on-points\",\"type\":\"hillshade\",\"source\":"
          "\"points\"}"
        )
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT,
    "source \"dem\" does not support circle layer \"dots\"",
    mln_rpc_add_style_layer(
      &rpc.client, map,
      (mln_msg_add_layer){
        .json = MLN_JSON_LITERAL(
          "{\"id\":\"dots\",\"type\":\"circle\",\"source\":\"dem\"}"
        )
      },
      rpc.mailbox, 1, NULL
    )
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(collision_groups_require_an_experimental_registry);
  RUN_TEST(a_listed_layer_reports_scalars_and_carries_the_source_ids);
  RUN_TEST(layer_properties_and_filters_round_trip_through_json);
  RUN_TEST(root_properties_match_serialization_and_null_resets_zoom);
  RUN_TEST(layer_json_serializes_the_current_layer);
  RUN_TEST(layers_list_in_style_order_after_moves);
  RUN_TEST(source_bindings_change_only_on_layers_that_take_a_source);
  RUN_TEST(a_layer_requires_a_source_that_supports_its_type);
}
