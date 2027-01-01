// Feature state: the map-owned store behind set, get, and remove, the
// selectors that address it, and its delivery to the renderer.

#include <math.h>

#include "support/style.h"
#include "support/test_support.h"

static mln_msg_feature_selector selector_with_id(
  const char* source_id, mln_msg_wire_feature_id feature_id
) {
  return (mln_msg_feature_selector){
    .source_id = mln_buffer_view_from_cstr(source_id),
    .feature_id = {true, feature_id},
  };
}

static mln_msg_wire_feature_id string_id(const char* text) {
  return (mln_msg_wire_feature_id){
    .kind = MLN_WIRE_FEATURE_ID_STRING,
    .data.string_value = mln_buffer_view_from_cstr(text),
  };
}

static mln_msg_wire_feature_id uint_id(uint64_t value) {
  return (mln_msg_wire_feature_id){
    .kind = MLN_WIRE_FEATURE_ID_U64, .data.u64_value = value
  };
}

static mln_msg_wire_feature_id int_id(int64_t value) {
  return (mln_msg_wire_feature_id){
    .kind = MLN_WIRE_FEATURE_ID_I64, .data.i64_value = value
  };
}

static mln_msg_wire_feature_id double_id(double value) {
  return (mln_msg_wire_feature_id){
    .kind = MLN_WIRE_FEATURE_ID_F64, .data.f64_value = value
  };
}

static mln_msg_feature_selector selector_for(
  const char* source_id, const char* source_layer_id, const char* feature_id
) {
  mln_msg_feature_selector selector = {
    .source_id = mln_buffer_view_from_cstr(source_id),
  };
  if (source_layer_id != NULL) {
    selector.source_layer_id =
      (mln_msg_option_string){true, mln_buffer_view_from_cstr(source_layer_id)};
  }
  if (feature_id != NULL) {
    selector.feature_id.present = true;
    selector.feature_id.value = string_id(feature_id);
  }
  return selector;
}

static void set_state(
  mln_map map, mln_msg_feature_selector selector, const char* state
) {
  MLN_TEST_RPC_OK(mln_rpc_set_feature_state(
    &rpc.client, map,
    (mln_msg_set_feature_state){selector, mln_json_cstr(state)},
    rpc.mailbox, 1, NULL
  ));
}

static void remove_state(mln_map map, mln_msg_feature_selector selector) {
  MLN_TEST_RPC_OK(mln_rpc_remove_feature_state(
    &rpc.client, map, selector, rpc.mailbox, 1, NULL
  ));
}

static void read_state(
  mln_map map, mln_msg_feature_selector selector, char* out, size_t capacity
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_feature_state(
    &rpc.client, map, selector, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  bool found = false;
  MLN_TEST_OK(mln_test_rpc_text(&rpc, out, capacity, &found));
  TEST_ASSERT_TRUE(found);
}

#define EXPECT_STATE(expected, map, selector)         \
  do {                                                \
    char state_json[256];                             \
    read_state((map), (selector), state_json, 256);   \
    TEST_ASSERT_EQUAL_STRING((expected), state_json); \
  } while (false)

static void state_merges_on_set_and_prunes_on_remove(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  const mln_msg_feature_selector feature =
    selector_for("points", NULL, "feature-1");

  // State belongs to the map store, so no style or source needs to exist.
  EXPECT_STATE("{}", map, feature);
  set_state(map, feature, "{\"hover\":true}");
  set_state(map, feature, "{\"count\":3}");
  set_state(map, feature, "{\"count\":4}");
  char merged[256];
  read_state(map, feature, merged, sizeof(merged));
  TEST_ASSERT_NOT_NULL(strstr(merged, "\"hover\":true"));
  TEST_ASSERT_NOT_NULL(strstr(merged, "\"count\":4"));
  TEST_ASSERT_NULL(strstr(merged, "\"count\":3"));

  mln_msg_feature_selector hover = feature;
  hover.state_key = (mln_msg_option_string){true, MLN_BUFFER_LITERAL("hover")};
  remove_state(map, hover);
  EXPECT_STATE("{\"count\":4}", map, feature);
  mln_msg_feature_selector count = hover;
  count.state_key = (mln_msg_option_string){true, MLN_BUFFER_LITERAL("count")};
  remove_state(map, count);
  EXPECT_STATE("{}", map, feature);
  set_state(map, feature, "{\"label\":\"a\"}");
  EXPECT_STATE("{\"label\":\"a\"}", map, feature);
  remove_state(map, feature);
  EXPECT_STATE("{}", map, feature);
  // An empty state key selects every key, as no key does.
  set_state(map, feature, "{\"label\":\"b\",\"n\":1}");
  mln_msg_feature_selector every_key = feature;
  every_key.state_key = (mln_msg_option_string){true, MLN_BUFFER_LITERAL("")};
  remove_state(map, every_key);
  EXPECT_STATE("{}", map, feature);

  // An empty string selects a single feature. An absent ID selects them all.
  const mln_msg_feature_selector empty_id = selector_for("points", NULL, "");
  set_state(map, empty_id, "{\"empty\":true}");
  set_state(map, feature, "{\"named\":true}");
  EXPECT_STATE("{\"empty\":true}", map, empty_id);
  EXPECT_STATE("{\"named\":true}", map, feature);
  remove_state(map, selector_for("points", NULL, NULL));
  EXPECT_STATE("{}", map, empty_id);
  EXPECT_STATE("{}", map, feature);

  const mln_msg_feature_selector roads_one =
    selector_for("tiles", "roads", "1");
  const mln_msg_feature_selector roads_two =
    selector_for("tiles", "roads", "2");
  const mln_msg_feature_selector water_one =
    selector_for("tiles", "water", "1");
  const mln_msg_feature_selector bare_one = selector_for("tiles", NULL, "1");
  const mln_msg_feature_selector other_one = selector_for("other", NULL, "1");
  set_state(map, roads_one, "{\"n\":1}");
  set_state(map, roads_two, "{\"n\":2}");
  set_state(map, water_one, "{\"n\":3}");
  set_state(map, bare_one, "{\"n\":4}");
  set_state(map, other_one, "{\"n\":5}");
  // An empty source layer ID is no source layer.
  EXPECT_STATE("{\"n\":4}", map, selector_for("tiles", "", "1"));

  remove_state(map, selector_for("tiles", "roads", NULL));
  EXPECT_STATE("{}", map, roads_one);
  EXPECT_STATE("{}", map, roads_two);
  EXPECT_STATE("{\"n\":3}", map, water_one);
  EXPECT_STATE("{\"n\":4}", map, bare_one);

  remove_state(map, selector_for("tiles", NULL, NULL));
  EXPECT_STATE("{}", map, bare_one);
  EXPECT_STATE("{\"n\":3}", map, water_one);
  EXPECT_STATE("{\"n\":5}", map, other_one);

  remove_state(map, selector_for("missing", NULL, NULL));
  remove_state(map, hover);
  EXPECT_STATE("{\"n\":5}", map, other_one);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_string_and_a_number_with_the_same_text_name_one_feature(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);

  set_state(map, selector_with_id("points", uint_id(7)), "{\"n\":1}");
  EXPECT_STATE("{\"n\":1}", map, selector_with_id("points", string_id("7")));
  EXPECT_STATE("{\"n\":1}", map, selector_with_id("points", int_id(7)));
  // A whole double's text has no trailing ".0".
  EXPECT_STATE("{\"n\":1}", map, selector_with_id("points", double_id(7.0)));
  EXPECT_STATE("{}", map, selector_with_id("points", string_id("7.0")));

  set_state(map, selector_with_id("points", int_id(-3)), "{\"n\":2}");
  EXPECT_STATE("{\"n\":2}", map, selector_with_id("points", string_id("-3")));
  set_state(map, selector_with_id("points", uint_id(UINT64_MAX)), "{\"n\":3}");
  EXPECT_STATE(
    "{\"n\":3}", map,
    selector_with_id("points", string_id("18446744073709551615"))
  );

  set_state(map, selector_with_id("points", int_id(INT64_MIN)), "{\"n\":6}");
  EXPECT_STATE(
    "{\"n\":6}", map,
    selector_with_id("points", string_id("-9223372036854775808"))
  );

  // A double's text is its shortest form, which printf's formats don't give.
  set_state(map, selector_with_id("points", double_id(0.1)), "{\"n\":4}");
  EXPECT_STATE("{\"n\":4}", map, selector_with_id("points", string_id("0.1")));
  set_state(map, selector_with_id("points", double_id(1e21)), "{\"n\":5}");
  EXPECT_STATE("{\"n\":5}", map, selector_with_id("points", string_id("1e21")));

  // Removal goes by the same text.
  remove_state(map, selector_with_id("points", string_id("7")));
  EXPECT_STATE("{}", map, selector_with_id("points", uint_id(7)));

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void malformed_selectors_are_rejected_at_submission(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_rpc rpc = mln_test_rpc_open();
  mln_msg_feature_selector all = selector_for("points", NULL, NULL);
  mln_msg_feature_selector feature = selector_with_id("points", uint_id(7));
  mln_msg_set_feature_state change = {
    .selector = all, .json = MLN_JSON_LITERAL("{}")
  };
  MLN_TEST_INVALID(
    mln_rpc_set_feature_state(&rpc.client, map, change, rpc.mailbox, 1, NULL)
  );
  MLN_TEST_INVALID(
    mln_rpc_feature_state(&rpc.client, map, all, rpc.mailbox, 1, NULL)
  );
  all.state_key = (mln_msg_option_string){true, MLN_BUFFER_LITERAL("hover")};
  MLN_TEST_INVALID(
    mln_rpc_remove_feature_state(&rpc.client, map, all, rpc.mailbox, 1, NULL)
  );
  all.state_key.value = MLN_BUFFER_LITERAL("");
  remove_state(map, all);

  const mln_msg_feature_selector invalid[] = {
    selector_for("", NULL, "1"),
    selector_with_id("points", double_id(NAN)),
    selector_with_id("points", double_id(-INFINITY)),
    selector_with_id("points", (mln_msg_wire_feature_id){.kind = 99}),
  };
  for (size_t i = 0; i < sizeof(invalid) / sizeof(invalid[0]); ++i) {
    MLN_TEST_INVALID(
      mln_rpc_feature_state(&rpc.client, map, invalid[i], rpc.mailbox, 1, NULL)
    );
  }
  const char* bad_json[] = {"", "{\"hover\":", "[true]"};
  change.selector = feature;
  for (size_t i = 0; i < sizeof(bad_json) / sizeof(bad_json[0]); ++i) {
    change.json = mln_json_cstr(bad_json[i]);
    MLN_TEST_INVALID(
      mln_rpc_set_feature_state(&rpc.client, map, change, rpc.mailbox, 1, NULL)
    );
  }

  // Bypass the client to send an unknown ID tag and a truncated integer.
  const mln_buffer_view malformed[] = {
    MLN_BUFFER_LITERAL("\1x\0\1\177\0"),
    MLN_BUFFER_LITERAL("\1x\0\1\1\200"),
  };
  for (size_t i = 0; i < sizeof(malformed) / sizeof(malformed[0]); ++i) {
    MLN_TEST_INVALID(mln_call_async(
      MLN_OP_FEATURE_STATE, map, malformed[i], (mln_buffer_view){0}, NULL,
      rpc.mailbox, 1, NULL, NULL
    ));
  }
  // Rejected submissions leave the correlation available.
  MLN_TEST_OK(
    mln_rpc_feature_state(&rpc.client, map, feature, rpc.mailbox, 1, NULL)
  );
  char state[8];
  MLN_TEST_OK(mln_test_rpc_text(&rpc, state, sizeof(state), NULL));
  TEST_ASSERT_EQUAL_STRING("{}", state);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

#define POINT_SOURCE_JSON                                           \
  "{\"type\":\"geojson\",\"data\":{\"type\":\"FeatureCollection\"," \
  "\"features\":[{\"type\":\"Feature\",\"id\":\"feature-1\","       \
  "\"properties\":{},\"geometry\":{\"type\":\"Point\","             \
  "\"coordinates\":[0,0]}}]}}"
#define CIRCLE_LAYER_JSON                                         \
  "{\"id\":\"circle\",\"type\":\"circle\",\"source\":\"points\"," \
  "\"paint\":{\"circle-radius\":8}}"

static const char point_style_json[] =
  "{\"version\":8,\"sources\":{\"points\":" POINT_SOURCE_JSON
  "},\"layers\":[" CIRCLE_LAYER_JSON "]}";

typedef struct rendered_query {
  const mln_test_render_fixture* fixture;
  mln_test_feature_list list;
} rendered_query;

static bool feature_rendered(void* context) {
  rendered_query* query = context;
  query->list = mln_test_style_query_rendered(query->fixture);
  return query->list.status == MLN_STATUS_OK && query->list.count == 1;
}

static void rendered_features_carry_state_from_the_last_frame(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(point_style_json));
  const mln_msg_feature_selector feature =
    selector_for("points", NULL, "feature-1");
  // Set before the source ever renders, so its first frame carries the state.
  set_state(map, feature, "{\"hover\":true}");

  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  rendered_query query = {.fixture = &fixture};
  TEST_ASSERT_TRUE(
    mln_test_style_render_until(&fixture, feature_rendered, &query, "a feature")
  );
  TEST_ASSERT_EQUAL_STRING("points", query.list.features[0].source_id);
  TEST_ASSERT_NOT_NULL(
    strstr(query.list.features[0].feature, "\"id\":\"feature-1\"")
  );
  TEST_ASSERT_TRUE(query.list.features[0].has_state);
  TEST_ASSERT_EQUAL_STRING("{\"hover\":true}", query.list.features[0].state);

  // The committed command reaches the store at once and the renderer only
  // with the next frame, and no frame has been requested since.
  set_state(map, feature, "{\"hover\":false}");
  EXPECT_STATE("{\"hover\":false}", map, feature);
  TEST_ASSERT_TRUE(feature_rendered(&query));
  TEST_ASSERT_EQUAL_STRING("{\"hover\":true}", query.list.features[0].state);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, mln_test_style_render_frame(&fixture)
  );
  TEST_ASSERT_TRUE(feature_rendered(&query));
  TEST_ASSERT_EQUAL_STRING("{\"hover\":false}", query.list.features[0].state);

  remove_state(map, feature);
  TEST_ASSERT_EQUAL_UINT32(
    MLN_FRAME_DISPOSITION_RENDERED, mln_test_style_render_frame(&fixture)
  );
  TEST_ASSERT_TRUE(feature_rendered(&query));
  TEST_ASSERT_FALSE(query.list.features[0].has_state);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Renders until the one point shows, carrying its state when `has_state`.
static void render_point(
  const mln_test_render_fixture* fixture, rendered_query* query, bool has_state
) {
  TEST_ASSERT_TRUE(
    mln_test_style_render_until(fixture, feature_rendered, query, "a feature")
  );
  TEST_ASSERT_EQUAL(has_state, query->list.features[0].has_state);
}

static void a_removed_source_takes_its_state_with_it(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(point_style_json));
  const mln_msg_feature_selector feature =
    selector_for("points", NULL, "feature-1");
  const mln_msg_feature_selector other = selector_for("other", NULL, "1");
  set_state(map, feature, "{\"hover\":true}");
  set_state(map, other, "{\"n\":1}");
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  rendered_query query = {.fixture = &fixture};
  render_point(&fixture, &query, true);

  MLN_TEST_RPC_OK(mln_rpc_remove_style_layer(
    &rpc.client, map, MLN_BUFFER_LITERAL("circle"), rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
    &rpc.client, map, MLN_BUFFER_LITERAL("points"), rpc.mailbox, 1, NULL
  ));
  EXPECT_STATE("{}", map, feature);
  EXPECT_STATE("{\"n\":1}", map, other);

  // No frame renders between the removal and the new source, so the renderer
  // keeps the source it drew under this ID.
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("points"), MLN_JSON_LITERAL(POINT_SOURCE_JSON)
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){.json = MLN_JSON_LITERAL(CIRCLE_LAYER_JSON)},
    rpc.mailbox, 1, NULL
  ));
  EXPECT_STATE("{}", map, feature);
  render_point(&fixture, &query, false);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void a_style_load_clears_every_source_state(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(point_style_json));
  const mln_msg_feature_selector feature =
    selector_for("points", NULL, "feature-1");
  const mln_msg_feature_selector other = selector_for("other", NULL, "1");
  set_state(map, feature, "{\"hover\":true}");
  set_state(map, other, "{\"n\":1}");
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  rendered_query query = {.fixture = &fixture};
  render_point(&fixture, &query, true);

  // The new style has the same source, which the renderer keeps.
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(point_style_json));
  EXPECT_STATE("{}", map, feature);
  EXPECT_STATE("{}", map, other);
  render_point(&fixture, &query, false);

  // State set once the style has loaded reaches its source.
  set_state(map, feature, "{\"hover\":true}");
  render_point(&fixture, &query, true);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// Points whose IDs are a string, an unsigned and a negative integer, and two
// doubles whose shortest forms printf's formats don't give.
static const char typed_id_style_json[] =
  "{\"version\":8,\"sources\":{\"points\":{\"type\":\"geojson\",\"data\":"
  "{\"type\":\"FeatureCollection\",\"features\":["
  "{\"type\":\"Feature\",\"id\":\"8\",\"properties\":{\"name\":\"string\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,0]}},"
  "{\"type\":\"Feature\",\"id\":7,\"properties\":{\"name\":\"uint\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[5,0]}},"
  "{\"type\":\"Feature\",\"id\":-3,\"properties\":{\"name\":\"int\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[-5,0]}},"
  "{\"type\":\"Feature\",\"id\":0.1,\"properties\":{\"name\":\"tenth\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,5]}},"
  "{\"type\":\"Feature\",\"id\":1e21,\"properties\":{\"name\":\"large\"},"
  "\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,-5]}}"
  "]}}},\"layers\":[{\"id\":\"circle\",\"type\":\"circle\",\"source\":"
  "\"points\",\"paint\":{\"circle-radius\":4}}]}";

static bool every_typed_id_feature_rendered(void* context) {
  rendered_query* query = context;
  query->list = mln_test_style_query_rendered(query->fixture);
  return query->list.status == MLN_STATUS_OK && query->list.count == 5;
}

static void typed_ids_reach_the_features_that_carry_them(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(typed_id_style_json));
  // Each ID has a type other than its feature's, except the doubles, so the
  // state reaches a feature only when the engine keys both by the same text.
  set_state(
    map, selector_with_id("points", uint_id(8)), "{\"name\":\"string\"}"
  );
  set_state(
    map, selector_with_id("points", string_id("7")), "{\"name\":\"uint\"}"
  );
  set_state(map, selector_with_id("points", int_id(-3)), "{\"name\":\"int\"}");
  set_state(
    map, selector_with_id("points", double_id(0.1)), "{\"name\":\"tenth\"}"
  );
  set_state(
    map, selector_with_id("points", double_id(1e21)), "{\"name\":\"large\"}"
  );

  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  rendered_query query = {.fixture = &fixture};
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, every_typed_id_feature_rendered, &query, "every feature"
  ));
  for (size_t i = 0; i < query.list.count; ++i) {
    const mln_test_feature* feature = &query.list.features[i];
    TEST_ASSERT_TRUE_MESSAGE(feature->has_state, feature->feature);
    // The state names the feature it was set for.
    char properties[128];
    snprintf(
      properties, sizeof(properties), "\"properties\":%s", feature->state
    );
    TEST_ASSERT_NOT_NULL_MESSAGE(
      strstr(feature->feature, properties), feature->feature
    );
  }

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(state_merges_on_set_and_prunes_on_remove);
  RUN_TEST(a_string_and_a_number_with_the_same_text_name_one_feature);
  RUN_TEST(malformed_selectors_are_rejected_at_submission);
  RUN_TEST(rendered_features_carry_state_from_the_last_frame);
  RUN_TEST(a_removed_source_takes_its_state_with_it);
  RUN_TEST(a_style_load_clears_every_source_state);
  RUN_TEST(typed_ids_reach_the_features_that_carry_them);
}
