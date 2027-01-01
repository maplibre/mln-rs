// Style command semantics shared by every style edit, and the style-wide values
// that belong to no layer.

#include <math.h>
#include <string.h>

#include "support/style.h"
#include "support/test_support.h"

static void style_commands_copy_inputs_and_fail_on_duplicate_or_missing_ids(
  void
) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  char id[] = "owned-source";
  char json[sizeof(MLN_TEST_EMPTY_GEOJSON_SOURCE)];
  memcpy(json, MLN_TEST_EMPTY_GEOJSON_SOURCE, sizeof(json));
  mln_test_rpc add = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_add_style_source(
    &add.client, map,
    (mln_msg_add_source){
      mln_buffer_view_from_cstr(id), mln_json_cstr(json)
    },
    add.mailbox, 1, NULL
  ));
  // The command copied both inputs before it returned.
  memset(id, 'x', strlen(id));
  memset(json, ' ', strlen(json));
  mln_test_rpc_wait(&add);
  MLN_TEST_OK(add.reply.status);
  mln_test_rpc_close(&add);
  TEST_ASSERT_TRUE(mln_test_style_source_exists(map, "owned-source"));

  const mln_buffer_view source = MLN_BUFFER_LITERAL("owned-source");
  const mln_buffer_view empty_source =
    MLN_BUFFER_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_ALREADY_EXISTS, "source \"owned-source\" already exists",
    mln_rpc_add_style_source(
      &rpc.client, map, (mln_msg_add_source){source, mln_json_text(empty_source)}, rpc.mailbox,
      1, NULL
    )
  );
  MLN_TEST_RPC_OK(
    mln_rpc_remove_style_source(&rpc.client, map, source, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_FALSE(mln_test_style_source_exists(map, "owned-source"));

  const uint8_t pixel[4] = {0, 0, 0, 0};
  const mln_buffer_view doomed = MLN_BUFFER_LITERAL("doomed-image");
  const mln_msg_set_style_image input = {.frame = {doomed, 1, 1, 4}};
  MLN_TEST_RPC_OK(mln_rpc_set_style_image(
    &rpc.client, map, input, (mln_buffer_view){pixel, sizeof(pixel)},
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(
    mln_rpc_remove_style_image(&rpc.client, map, doomed, rpc.mailbox, 1, NULL)
  );
  TEST_ASSERT_FALSE(mln_test_has_image(map, "doomed-image"));
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "style image \"doomed-image\" does not exist",
    mln_rpc_remove_style_image(&rpc.client, map, doomed, rpc.mailbox, 1, NULL)
  );

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void missing_style_ids_report_not_found(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_styled_map(runtime);
  const mln_buffer_view layer = MLN_BUFFER_LITERAL("absent-layer");
  const mln_buffer_view source = MLN_BUFFER_LITERAL("absent-source");
  const mln_buffer_view none = MLN_BUFFER_LITERAL("");
  const char* missing_layer = "layer \"absent-layer\" does not exist";
  const char* missing_source = "source \"absent-source\" does not exist";

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_layer,
    mln_rpc_remove_style_layer(&rpc.client, map, layer, rpc.mailbox, 1, NULL)
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_layer,
    mln_rpc_move_style_layer(
      &rpc.client, map,
      (mln_msg_move_layer){
        .layer_id = layer, .before = mln_test_optional_string(none)
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_layer,
    mln_rpc_set_style_layer_property(
      &rpc.client, map,
      (mln_msg_set_layer_property){
        layer, MLN_BUFFER_LITERAL("circle-radius"), MLN_JSON_LITERAL("4")
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "before_layer_id \"absent-layer\" does not exist",
    mln_rpc_add_style_layer(
      &rpc.client, map,
      (mln_msg_add_layer){
        .json =
          MLN_JSON_LITERAL("{\"id\":\"backdrop\",\"type\":\"background\"}"),
        .before = mln_test_optional_string(layer)
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND,
    "layer \"hillshade\" uses source \"absent-source\", which does not exist",
    mln_rpc_add_style_layer(
      &rpc.client, map,
      (mln_msg_add_layer){
        .json = MLN_JSON_LITERAL(
          "{\"id\":\"hillshade\",\"type\":\"hillshade\",\"source\":\"absent-"
          "source\"}"
        ),
        .before = mln_test_optional_string(none)
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_remove_style_source(&rpc.client, map, source, rpc.mailbox, 1, NULL)
  );
  const mln_msg_image_source_update image_source = {
    .source_id = source,
    .coordinates = {true, {{1, 0}, {1, 1}, {0, 1}, {0, 0}}},
    .url = {true, MLN_BUFFER_LITERAL("fixture://image.png")},
  };
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_update_image_source(
      &rpc.client, map, image_source, (mln_buffer_view){0}, rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_set_geo_json_source_url(
      &rpc.client, map,
      (mln_msg_source_url){
        source, MLN_BUFFER_LITERAL("fixture://points.geojson")
      },
      rpc.mailbox, 1, NULL
    )
  );
  const mln_msg_source_options source_options = {
    .source_id = source,
    .is_volatile = {true, true},
    .synchronous_tiling = {true, true},
  };
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_set_style_source_options(
      &rpc.client, map, source_options, rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_invalidate_source_tiles(
      &rpc.client, map,
      (mln_msg_invalidate_source_tiles){
        .source_id = source,
        .tiles =
          {.kind = MLN_TILE_SELECTION_TILE,
           .data.tile_value =
             (mln_msg_wire_canonical_tile_id){.z = 0, .x = 0, .y = 0}}
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_invalidate_source_tiles(
      &rpc.client, map,
      (mln_msg_invalidate_source_tiles){
        .source_id = source,
        .tiles =
          {.kind = MLN_TILE_SELECTION_REGION,
           .data.region_value = (mln_msg_geo_bounds){{-1, -1}, {1, 1}}}
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, missing_source,
    mln_rpc_invalidate_source_tiles(
      &rpc.client, map,
      (mln_msg_invalidate_source_tiles){
        .source_id = source, .tiles = {.kind = MLN_TILE_SELECTION_ALL}
      },
      rpc.mailbox, 1, NULL
    )
  );

  // A query of one attribute of a missing layer completes with
  // MLN_STATUS_NOT_FOUND too.
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_NOT_FOUND, "",
    mln_rpc_style_layer_property(
      &rpc.client, map,
      (mln_msg_layer_property){layer, MLN_BUFFER_LITERAL("circle-radius")},
      rpc.mailbox, 1, NULL
    )
  );
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void read_global_state(mln_map map, char* out, size_t capacity) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_global_state(&rpc.client, map, rpc.mailbox, 1, NULL));
  bool found = false;
  MLN_TEST_OK(mln_test_rpc_text(&rpc, out, capacity, &found));
  TEST_ASSERT_TRUE(found);
}

static void set_global_state(mln_map map, const char* value) {
  MLN_TEST_RPC_OK(mln_rpc_set_global_state_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("theme"), mln_json_cstr(value)
    },
    rpc.mailbox, 1, NULL
  ));
}

#define EXPECT_GLOBAL_STATE(expected, map)          \
  do {                                              \
    char state[128];                                \
    read_global_state((map), state, sizeof(state)); \
    TEST_ASSERT_EQUAL_STRING((expected), state);    \
  } while (false)

static void global_state_reads_back_defaults_and_set_properties(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_rpc invalid = mln_test_rpc_open();
  MLN_TEST_INVALID(mln_rpc_global_state(&invalid.client, map, 0, 1, NULL));
  mln_msg_set_property malformed = {
    .name = {.data = NULL, .size = 1}, .json = MLN_JSON_LITERAL("true")
  };
  MLN_TEST_INVALID(mln_rpc_set_global_state_property(
    &invalid.client, map, malformed, invalid.mailbox, 1, NULL
  ));
  mln_test_rpc_close(&invalid);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_STATE, "style is not loaded",
    mln_rpc_set_global_state_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("theme"), MLN_JSON_LITERAL("true")
      },
      rpc.mailbox, 1, NULL
    )
  );

  static const char stateful_style[] =
    "{\"version\":8,\"sources\":{},\"layers\":[],"
    "\"state\":{\"theme\":{\"default\":\"light\"}}}";
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(stateful_style));
  EXPECT_GLOBAL_STATE("{\"theme\":\"light\"}", map);
  set_global_state(map, "[\"dark\",{\"enabled\":true}]");
  EXPECT_GLOBAL_STATE("{\"theme\":[\"dark\",{\"enabled\":true}]}", map);
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "",
    mln_rpc_set_global_state_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("theme"), MLN_JSON_LITERAL("{not json")
      },
      rpc.mailbox, 1, NULL
    )
  );
  EXPECT_GLOBAL_STATE("{\"theme\":[\"dark\",{\"enabled\":true}]}", map);
  set_global_state(map, "null");
  EXPECT_GLOBAL_STATE("{\"theme\":\"light\"}", map);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void read_loaded_style_json(mln_map map, char* out, size_t capacity) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_loaded_style_json(&rpc.client, map, rpc.mailbox, 1, NULL)
  );
  bool found = false;
  MLN_TEST_OK(mln_test_rpc_text(&rpc, out, capacity, &found));
  TEST_ASSERT_TRUE(found);
}

static void the_loaded_style_document_reads_back_as_loaded(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  char document[512];
  read_loaded_style_json(map, document, sizeof(document));
  TEST_ASSERT_EQUAL_STRING("", document);

  static const char named_style[] =
    "{\"version\":8,\"name\":\"loaded\",\"sources\":{},\"layers\":[]}";
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(named_style));
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("added-later"),
      MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));
  read_loaded_style_json(map, document, sizeof(document));
  TEST_ASSERT_EQUAL_STRING(named_style, document);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Expects one root property's JSON, or "" when the style doesn't set it.
static void expect_root_property(
  const char* expected, mln_map map, const char* name
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_root_property(
    &rpc.client, map, mln_buffer_view_from_cstr(name), rpc.mailbox, 1, NULL
  ));
  char value[128];
  MLN_TEST_OK(mln_test_rpc_text(&rpc, value, sizeof(value), NULL));
  TEST_ASSERT_EQUAL_STRING(expected, value);
}

static void root_properties_change_the_light_and_the_transition(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  expect_root_property("", map, "light");
  // MapLibre gives a style without a transition its default duration.
  expect_root_property("{\"duration\":300}", map, "transition");

  MLN_TEST_RPC_OK(mln_rpc_set_style_root_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("light"),
      MLN_JSON_LITERAL("{\"intensity\":0.5,\"anchor\":\"viewport\"}")
    },
    rpc.mailbox, 1, NULL
  ));
  expect_root_property(
    "{\"anchor\":\"viewport\",\"intensity\":0.5}", map, "light"
  );

  MLN_TEST_RPC_OK(mln_rpc_set_style_root_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("transition"),
      MLN_JSON_LITERAL("{\"delay\":50,\"duration\":300}")
    },
    rpc.mailbox, 1, NULL
  ));
  expect_root_property("{\"duration\":300,\"delay\":50}", map, "transition");

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "style root property \"light\"",
    mln_rpc_set_style_root_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("light"), MLN_JSON_LITERAL("{\"anchor\":7}")
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not valid JSON",
    mln_rpc_set_style_root_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("transition"), MLN_JSON_LITERAL("{")
      },
      rpc.mailbox, 1, NULL
    )
  );
  expect_root_property(
    "{\"anchor\":\"viewport\",\"intensity\":0.5}", map, "light"
  );

  MLN_TEST_RPC_OK(mln_rpc_set_style_root_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("light"), MLN_JSON_LITERAL("null")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_style_root_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("transition"), MLN_JSON_LITERAL("null")
    },
    rpc.mailbox, 1, NULL
  ));
  expect_root_property("", map, "light");
  expect_root_property("{\"duration\":300}", map, "transition");

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The library reads the other root properties from the style as it loaded,
// and can't change the sprite or the font faces after.
static void other_root_properties_read_back_as_loaded_and_reject_changes(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"name\":\"plain\",\"sources\":{},\"layers\":[],"
           "\"projection\":{\"type\":\"globe\"}}"
         )
  );
  expect_root_property("8", map, "version");
  expect_root_property("\"plain\"", map, "name");
  expect_root_property("{\"type\":\"globe\"}", map, "projection");
  expect_root_property("", map, "sky");

  static const struct {
    const char* name;
    const char* value;
  } unsupported[] = {
    {"sprite", "\"sprite\""},
    {"font-faces", "{}"},
  };
  for (size_t index = 0; index < sizeof(unsupported) / sizeof(unsupported[0]);
       index += 1) {
    const mln_buffer_view name = {
      .data = (const uint8_t*)unsupported[index].name,
      .size = strlen(unsupported[index].name),
    };
    const mln_buffer_view value = {
      .data = (const uint8_t*)unsupported[index].value,
      .size = strlen(unsupported[index].value),
    };
    MLN_TEST_RPC_EXPECT(
      MLN_STATUS_UNSUPPORTED, unsupported[index].name,
      mln_rpc_set_style_root_property(
        &rpc.client, map, (mln_msg_set_property){name, mln_json_text(value)}, rpc.mailbox, 1,
        NULL
      )
    );
  }
  expect_root_property("{\"type\":\"globe\"}", map, "projection");

  static const char* const rejected[] = {"layers", "sources", "Light", "fog"};
  for (size_t index = 0; index < sizeof(rejected) / sizeof(rejected[0]);
       index += 1) {
    const mln_buffer_view name = {
      .data = (const uint8_t*)rejected[index],
      .size = strlen(rejected[index]),
    };
    MLN_TEST_RPC_EXPECT(
      MLN_STATUS_INVALID_ARGUMENT, "not a style root property",
      mln_rpc_set_style_root_property(
        &rpc.client, map,
        (mln_msg_set_property){name, MLN_JSON_LITERAL("{}")}, rpc.mailbox, 1,
        NULL
      )
    );
    mln_test_rpc rpc = mln_test_rpc_open();
    MLN_TEST_OK(
      mln_rpc_style_root_property(&rpc.client, map, name, rpc.mailbox, 1, NULL)
    );
    char value[8];
    TEST_ASSERT_EQUAL_INT(
      MLN_STATUS_INVALID_ARGUMENT,
      mln_test_rpc_text(&rpc, value, sizeof(value), NULL)
    );
  }

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Sets a root property, and returns how the command completed. The library can
// refuse a property that it can't change while the style is loaded.
static mln_status set_root_property(
  mln_map map, const char* name, const char* value
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const mln_msg_set_property input = {
    mln_buffer_view_from_cstr(name), mln_json_cstr(value)
  };
  MLN_TEST_OK(mln_rpc_set_style_root_property(
    &rpc.client, map, input, rpc.mailbox, 1, NULL
  ));
  mln_test_rpc_wait(&rpc);
  const mln_status status = rpc.reply.status;
  if (status == MLN_STATUS_UNSUPPORTED) {
    mln_test_rpc_expect(&rpc, status, name);
  } else {
    mln_test_rpc_expect(&rpc, MLN_STATUS_OK, "");
  }
  mln_test_rpc_close(&rpc);
  return status;
}

// The terrain changes while the style is loaded, and reads back as set. A
// source that the style has must be a raster-dem source; one it lacks is fine.
static void the_terrain_changes_and_reads_back(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, mln_test_empty_style_json);
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("dem"),
      MLN_JSON_LITERAL(
        "{\"type\":\"raster-dem\",\"tiles\":[\"fixture://"
        "dem/{z}/{x}/{y}.png\"]}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("points"),
      MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));
  expect_root_property("", map, "terrain");

  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK, set_root_property(map, "terrain", "{\"source\":\"dem\"}")
  );
  expect_root_property(
    "{\"source\":\"dem\",\"exaggeration\":1.0}", map, "terrain"
  );
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK, set_root_property(
                     map, "terrain", "{\"source\":\"dem\",\"exaggeration\":2.5}"
                   )
  );
  expect_root_property(
    "{\"source\":\"dem\",\"exaggeration\":2.5}", map, "terrain"
  );

  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "not a raster-dem source",
    mln_rpc_set_style_root_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("terrain"),
        MLN_JSON_LITERAL("{\"source\":\"points\"}")
      },
      rpc.mailbox, 1, NULL
    )
  );
  MLN_TEST_RPC_EXPECT(
    MLN_STATUS_INVALID_ARGUMENT, "style root property \"terrain\"",
    mln_rpc_set_style_root_property(
      &rpc.client, map,
      (mln_msg_set_property){
        MLN_BUFFER_LITERAL("terrain"),
        MLN_JSON_LITERAL("{\"source\":\"dem\",\"exaggeration\":-1}")
      },
      rpc.mailbox, 1, NULL
    )
  );
  expect_root_property(
    "{\"source\":\"dem\",\"exaggeration\":2.5}", map, "terrain"
  );

  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK, set_root_property(map, "terrain", "{\"source\":\"later\"}")
  );
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK, set_root_property(map, "terrain", "null")
  );
  expect_root_property("", map, "terrain");

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The projection and the sky change while the style is loaded, and read back
// as set, where the library can change them. Where it can't, they read back as
// the style loaded them.
static void the_projection_and_the_sky_change(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{},\"layers\":[],"
           "\"projection\":{\"type\":\"globe\"}}"
         )
  );

  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK,
    set_root_property(map, "projection", "{\"type\":\"mercator\"}")
  );
  expect_root_property("{\"type\":\"mercator\"}", map, "projection");
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK, set_root_property(map, "projection", "null")
  );
  expect_root_property("", map, "projection");

  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_OK, set_root_property(map, "sky", "{\"sky-color\":\"#ff0000\"}")
  );
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_root_property(
    &rpc.client, map, MLN_BUFFER_LITERAL("sky"), rpc.mailbox, 1, NULL
  ));
  char value[128];
  MLN_TEST_OK(mln_test_rpc_text(&rpc, value, sizeof(value), NULL));
  TEST_ASSERT_NOT_NULL_MESSAGE(strstr(value, "\"sky-color\""), value);
  TEST_ASSERT_EQUAL_INT(MLN_STATUS_OK, set_root_property(map, "sky", "null"));
  expect_root_property("", map, "sky");

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(style_commands_copy_inputs_and_fail_on_duplicate_or_missing_ids);
  RUN_TEST(missing_style_ids_report_not_found);
  RUN_TEST(global_state_reads_back_defaults_and_set_properties);
  RUN_TEST(the_loaded_style_document_reads_back_as_loaded);
  RUN_TEST(root_properties_change_the_light_and_the_transition);
  RUN_TEST(other_root_properties_read_back_as_loaded_and_reject_changes);
  RUN_TEST(the_projection_and_the_sky_change);
  RUN_TEST(the_terrain_changes_and_reads_back);
}
