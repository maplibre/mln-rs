// Which map changes reach the next frame, and what a frame result reports.

#include "support/frames.h"
#include "support/resources.h"
#include "support/style.h"
#include "support/test_support.h"

// The premultiplied RGBA of the pixel at the center of the latest frame.
static void read_center_pixel(
  const mln_test_render_fixture* fixture, uint8_t out[4]
) {
  mln_test_rpc readback = mln_test_rpc_open();
  const mln_msg_pixel_layout layout = mln_test_read_texture(fixture, &readback);
  TEST_ASSERT_EQUAL_UINT32(64, layout.width);
  TEST_ASSERT_EQUAL_UINT32(64, layout.height);
  const size_t offset = (size_t)(layout.height / 2) * layout.stride +
                        (size_t)(layout.width / 2) * 4;
  memcpy(out, (const uint8_t*)readback.payload.data + offset, 4);
  mln_test_rpc_close(&readback);
}

static void expect_center_pixel(
  const mln_test_render_fixture* fixture, const uint8_t expected[4],
  const char* label
) {
  uint8_t pixel[4];
  read_center_pixel(fixture, pixel);
  TEST_ASSERT_EQUAL_HEX8_ARRAY_MESSAGE(expected, pixel, 4, label);
}

static void set_property(mln_map map, const char* property, const char* value) {
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("background"), mln_buffer_view_from_cstr(property),
      mln_json_cstr(value)
    },
    rpc.mailbox, 1, NULL
  ));
}

static const mln_msg_feature_selector point_one = {
  .source_id = {.data = "point", .size = 5},
  .feature_id = {true, {.kind = MLN_WIRE_FEATURE_ID_U64, .data.u64_value = 1}},
};

static void set_selected(mln_map map, const char* state) {
  MLN_TEST_RPC_OK(mln_rpc_set_feature_state(
    &rpc.client, map,
    (mln_msg_set_feature_state){point_one, mln_json_cstr(state)},
    rpc.mailbox, 1, NULL
  ));
}

static const uint8_t red[4] = {255, 0, 0, 255};
static const uint8_t green[4] = {0, 255, 0, 255};
static const uint8_t blue[4] = {0, 0, 255, 255};
static const uint8_t clear[4] = {0, 0, 0, 0};

static const uint8_t red_swatch[16] = {
  255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 255,
};

static void add_swatch(mln_map map) {
  const mln_msg_set_style_image input = {
    .frame = {MLN_BUFFER_LITERAL("swatch"), 2, 2, 8}
  };
  MLN_TEST_RPC_OK(mln_rpc_set_style_image(
    &rpc.client, map, input, (mln_buffer_view){red_swatch, sizeof(red_swatch)},
    rpc.mailbox, 1, NULL
  ));
}

// A value written under a long delay, whose delay is cleared before any frame
// renders: a frame that reused the layer's cached transition would still hold
// the old color.
static void recolor_under_a_cleared_delay(
  mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
) {
  (void)runtime;
  (void)fixture;
  set_property(
    map, "background-color-transition", "{\"duration\":0,\"delay\":60000}"
  );
  set_property(map, "background-color", "\"#0000ff\"");
  set_property(
    map, "background-color-transition", "{\"duration\":0,\"delay\":0}"
  );
}

// Clearing renderer data drops the state the renderer was given, so the next
// frame must be given the map's feature state again.
static void select_then_clear_renderer_data(
  mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
) {
  set_selected(map, "{\"selected\":true}");
  mln_test_render_until_idle(runtime, map, fixture);
  expect_center_pixel(fixture, green, "the selected point");
  MLN_TEST_OK(mln_test_render_run(fixture, mln_rpc_clear_data));
}

static void add_the_late_source(
  mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
) {
  (void)runtime;
  (void)fixture;
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("late"),
      MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_geo_json_source_data(
    &rpc.client, map, MLN_BUFFER_LITERAL("late"),
    MLN_BUFFER_LITERAL(
      "{\"type\":\"Feature\",\"properties\":{},\"geometry\":"
      "{\"type\":\"Point\",\"coordinates\":[0,0]}}"
    ),
    rpc.mailbox, 1, NULL
  ));
}

static void remove_the_swatch(
  mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
) {
  (void)runtime;
  (void)fixture;
  MLN_TEST_RPC_OK(mln_rpc_remove_style_image(
    &rpc.client, map, MLN_BUFFER_LITERAL("swatch"), rpc.mailbox, 1, NULL
  ));
}

static void set_the_global_color(
  mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
) {
  (void)runtime;
  (void)fixture;
  MLN_TEST_RPC_OK(mln_rpc_set_global_state_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("color"), MLN_JSON_LITERAL("\"#0000ff\"")
    },
    rpc.mailbox, 1, NULL
  ));
}

typedef struct pixel_row {
  const char* label;
  const char* style;
  // Runs before the first frame, or null.
  void (*prepare)(mln_map map);
  const uint8_t* before;
  void (*mutate)(
    mln_runtime runtime, mln_map map, const mln_test_render_fixture* fixture
  );
  const uint8_t* after;
} pixel_row;

static const pixel_row pixel_rows[] = {
  {"a transition change reaches the pending frame",
   "{\"version\":8,\"sources\":{},\"transition\":{\"duration\":0},"
   "\"layers\":[{\"id\":\"background\",\"type\":\"background\","
   "\"paint\":{\"background-color\":\"#ff0000\"}}]}",
   NULL, red, recolor_under_a_cleared_delay, blue},
  {"cleared renderer data gets the feature state again",
   "{\"version\":8,\"transition\":{\"duration\":0},\"sources\":{\"point\":"
   "{\"type\":\"geojson\",\"data\":{\"type\":\"Feature\",\"id\":1,"
   "\"properties\":{},\"geometry\":{\"type\":\"Point\",\"coordinates\":"
   "[0,0]}}}},\"layers\":[{\"id\":\"point\",\"type\":\"circle\",\"source\":"
   "\"point\",\"paint\":{\"circle-radius\":20,\"circle-color\":[\"case\","
   "[\"boolean\",[\"feature-state\",\"selected\"],false],\"#00ff00\","
   "\"#ff0000\"]}}]}",
   NULL, red, select_then_clear_renderer_data, green},
  {"a source added after its layer renders",
   "{\"version\":8,\"transition\":{\"duration\":0},\"sources\":{},"
   "\"layers\":[{\"id\":\"point\",\"type\":\"circle\",\"source\":\"late\","
   "\"paint\":{\"circle-radius\":20,\"circle-color\":\"#00ff00\"}}]}",
   NULL, clear, add_the_late_source, green},
  // The opaque base makes the removal visible where a shared context keeps
  // its color buffer between frames.
  {"a removed pattern image stops painting",
   "{\"version\":8,\"transition\":{\"duration\":0},\"sources\":{},"
   "\"layers\":[{\"id\":\"base\",\"type\":\"background\",\"paint\":"
   "{\"background-color\":\"#0000ff\"}},{\"id\":\"pattern\",\"type\":"
   "\"background\",\"paint\":{\"background-pattern\":\"swatch\"}}]}",
   add_swatch, red, remove_the_swatch, blue},
  {"a global state change repaints what reads it",
   "{\"version\":8,\"transition\":{\"duration\":0},\"state\":{\"color\":"
   "{\"default\":\"#ff0000\"}},\"sources\":{},\"layers\":[{\"id\":"
   "\"background\",\"type\":\"background\",\"paint\":{\"background-color\":"
   "[\"global-state\",\"color\"]}}]}",
   NULL, red, set_the_global_color, blue},
};

static void each_mutation_reaches_the_pixels_of_an_update_driven_host(void) {
  for (size_t index = 0; index < sizeof(pixel_rows) / sizeof(pixel_rows[0]);
       index += 1) {
    const pixel_row* row = &pixel_rows[index];
    mln_runtime runtime = mln_test_create_runtime();
    mln_map map = mln_test_create_map(runtime);
    mln_test_render_fixture fixture = {0};
    TEST_ASSERT_TRUE_MESSAGE(
      mln_test_render_fixture_create_offscreen(map, &fixture), row->label
    );
    MLN_TEST_OK_MESSAGE(
      mln_test_map_set_style_json(map, mln_buffer_view_from_cstr(row->style)),
      row->label
    );
    if (row->prepare != NULL) {
      row->prepare(map);
    }
    mln_test_render_until_idle(runtime, map, &fixture);
    expect_center_pixel(&fixture, row->before, row->label);
    row->mutate(runtime, map, &fixture);
    mln_test_render_until_idle(runtime, map, &fixture);
    expect_center_pixel(&fixture, row->after, row->label);
    mln_test_render_fixture_destroy(&fixture);
    mln_test_destroy_map(map);
    mln_test_destroy_runtime(runtime);
  }
}

static void a_frame_shows_a_command_group_whole_or_not_at_all(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(mln_test_map_set_style_json(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{},\"transition\":{\"duration\":0},"
           "\"layers\":[{\"id\":\"background\",\"type\":\"background\","
           "\"paint\":{\"background-color\":\"#ff0000\"}}]}"
         )
  ));
  mln_test_render_until_idle(runtime, map, &fixture);
  expect_center_pixel(&fixture, red, "before the group");

  mln_test_begin_group(map);
  set_property(map, "background-color", "\"#0000ff\"");
  mln_test_render_demand_forced(&fixture, 1);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(&fixture);
  mln_test_free_frames(batch);
  expect_center_pixel(&fixture, red, "inside the group");

  set_property(map, "background-color", "\"#00ff00\"");
  mln_test_end_group(map);
  mln_test_render_until_idle(runtime, map, &fixture);
  expect_center_pixel(&fixture, green, "after the group");

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

static void feature_state_stays_with_the_update_held_by_a_command_group(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(mln_test_map_set_style_json(
    map,
    MLN_BUFFER_LITERAL(
      "{\"version\":8,\"transition\":{\"duration\":0},\"sources\":{\"point\":"
      "{\"type\":\"geojson\",\"data\":{\"type\":\"Feature\",\"id\":1,"
      "\"properties\":{},\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,0]"
      "}}}},"
      "\"layers\":[{\"id\":\"point\",\"type\":\"circle\",\"source\":\"point\","
      "\"paint\":{\"circle-radius\":20,\"circle-color\":[\"case\","
      "[\"boolean\",[\"feature-state\",\"selected\"],false],\"#00ff00\",\"#"
      "ff0000\"]}}]}"
    )
  ));
  mln_test_render_until_idle(runtime, map, &fixture);
  expect_center_pixel(&fixture, red, "before the feature-state group");
  mln_test_begin_group(map);
  set_selected(map, "{\"selected\":true}");
  mln_test_render_demand_forced(&fixture, 9001);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(&fixture);
  const mln_msg_frame_result held = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  uint8_t inside[4];
  read_center_pixel(&fixture, inside);
  mln_test_end_group(map);
  mln_test_render_until_idle(runtime, map, &fixture);
  uint8_t after[4];
  read_center_pixel(&fixture, after);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  TEST_ASSERT_EQUAL_UINT64(9001, held.token);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, held.disposition);
  TEST_ASSERT_EQUAL_HEX8_ARRAY_MESSAGE(
    red, inside, 4, "inside the feature-state group"
  );
  TEST_ASSERT_EQUAL_HEX8_ARRAY_MESSAGE(
    green, after, 4, "after the feature-state group"
  );
}

typedef struct update_state {
  mln_msg_tile_settings initial_tile;
} update_state;

static void add_empty_geojson(mln_map map, update_state* state) {
  (void)state;
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("geo"),
      MLN_JSON_LITERAL(MLN_TEST_EMPTY_GEOJSON_SOURCE)
    },
    rpc.mailbox, 1, NULL
  ));
}
static void remove_geojson(mln_map map, update_state* state) {
  (void)state;
  MLN_TEST_RPC_OK(mln_rpc_remove_style_source(
    &rpc.client, map, MLN_BUFFER_LITERAL("geo"), rpc.mailbox, 1, NULL
  ));
}
static const uint8_t white_pixel[4] = {255, 255, 255, 255};
static void add_image_source(mln_map map, update_state* state) {
  (void)state;
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("image"),
      MLN_JSON_LITERAL(
        "{\"type\":\"image\",\"coordinates\":[[-1,1],[1,1],[1,-1],[-1,-1]]}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
}
static void set_image_source_image(mln_map map, update_state* state) {
  (void)state;
  const mln_msg_image_source_update input = {
    .source_id = MLN_BUFFER_LITERAL("image"),
    .image = {true, {1, 1, 4}},
  };
  MLN_TEST_RPC_OK(mln_rpc_update_image_source(
    &rpc.client, map, input,
    (mln_buffer_view){white_pixel, sizeof(white_pixel)}, rpc.mailbox, 1, NULL
  ));
}
static void add_icon(mln_map map, update_state* state) {
  (void)state;
  const mln_msg_set_style_image input = {
    .frame = {MLN_BUFFER_LITERAL("icon"), 1, 1, 4}
  };
  MLN_TEST_RPC_OK(mln_rpc_set_style_image(
    &rpc.client, map, input,
    (mln_buffer_view){white_pixel, sizeof(white_pixel)}, rpc.mailbox, 1, NULL
  ));
}
static void remove_icon(mln_map map, update_state* state) {
  (void)state;
  MLN_TEST_RPC_OK(mln_rpc_remove_style_image(
    &rpc.client, map, MLN_BUFFER_LITERAL("icon"), rpc.mailbox, 1, NULL
  ));
}
static void set_map_options(mln_map map, const mln_msg_map_settings* options) {
  MLN_TEST_RPC_OK(
    mln_rpc_set_map_settings(&rpc.client, map, *options, rpc.mailbox, 1, NULL)
  );
}
static void raise_prefetch_delta(mln_map map, update_state* state) {
  mln_msg_map_settings options = {0};
  options.prefetch_zoom_delta.present = true;
  options.prefetch_zoom_delta.value =
    state->initial_tile.prefetch_zoom_delta + 1;
  set_map_options(map, &options);
}
static void lower_lod_zoom_tolerance(mln_map map, update_state* state) {
  (void)state;
  mln_msg_map_settings options = {0};
  options.lod_zoom_tolerance.present = true;
  options.lod_zoom_tolerance.value = 0.0;
  set_map_options(map, &options);
}
static void set_layer_transition(mln_map map, update_state* state) {
  (void)state;
  set_property(map, "background-color-transition", "{\"duration\":123}");
}
static void set_style_transition(mln_map map, update_state* state) {
  (void)state;
  MLN_TEST_RPC_OK(mln_rpc_set_style_root_property(
    &rpc.client, map,
    (mln_msg_set_property){
      MLN_BUFFER_LITERAL("transition"), MLN_JSON_LITERAL("{\"duration\":123}")
    },
    rpc.mailbox, 1, NULL
  ));
}
static void select_point(mln_map map, update_state* state) {
  (void)state;
  set_selected(map, "{\"selected\":true}");
}
static void merge_no_state(mln_map map, update_state* state) {
  (void)state;
  set_selected(map, "{}");
}
static void remove_point_state(mln_map map, update_state* state) {
  (void)state;
  MLN_TEST_RPC_OK(mln_rpc_remove_feature_state(
    &rpc.client, map, point_one, rpc.mailbox, 1, NULL
  ));
}

typedef struct update_row {
  const char* label;
  void (*mutate)(mln_map map, update_state* state);
  // Whether the command must publish a render update. A command that changes
  // nothing the renderer draws must publish none.
  bool publishes;
} update_row;

// Each row runs after the ones before it on one map, so a repeated row
// measures a command that changes nothing.
//
// The map fence after each row orders the updates that its command publishes
// before the count, which is what lets a row assert none. That holds only while
// no work that finishes on a worker is in flight. The style's GeoJSON indexes
// in the background, so the case renders until the map settles before the
// first row. The added GeoJSON source has no data, and the image source takes
// pixels, so no row starts such work. A row that fetched or parsed data
// asynchronously would need its own fence.
static const update_row update_rows[] = {
  {"a GeoJSON source added", add_empty_geojson, true},
  {"a source removed", remove_geojson, true},
  {"an image source added", add_image_source, true},
  {"an image source's image set", set_image_source_image, true},
  {"a style image added", add_icon, true},
  {"a style image removed", remove_icon, true},
  {"the prefetch delta raised", raise_prefetch_delta, true},
  {"the prefetch delta unchanged", raise_prefetch_delta, false},
  {"the LOD zoom tolerance lowered", lower_lod_zoom_tolerance, true},
  {"the LOD zoom tolerance unchanged", lower_lod_zoom_tolerance, false},
  {"a layer transition set", set_layer_transition, true},
  {"the style transition set", set_style_transition, true},
  {"feature state set", select_point, true},
  {"the same feature state set again", select_point, false},
  {"an empty feature state merged", merge_no_state, false},
  {"feature state removed", remove_point_state, true},
  {"absent feature state removed", remove_point_state, false},
};

static void each_mutation_publishes_a_render_update_only_when_it_changes(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  MLN_TEST_OK(mln_test_map_set_style_json(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{\"point\":{\"type\":\"geojson\","
           "\"data\":{\"type\":\"Feature\",\"id\":1,\"properties\":{},"
           "\"geometry\":{\"type\":\"Point\",\"coordinates\":[0,0]}}}},"
           "\"layers\":[{\"id\":\"background\",\"type\":\"background\"}]}"
         )
  ));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  mln_test_render_until_idle(runtime, map, &fixture);
  update_state state = {0};
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, NULL));
  state.initial_tile = snapshot.tile;

  for (size_t index = 0; index < sizeof(update_rows) / sizeof(update_rows[0]);
       index += 1) {
    const update_row* row = &update_rows[index];
    mln_view_map_snapshot before = {0};
    MLN_TEST_OK(mln_test_snapshot(map, &before, NULL));
    row->mutate(map, &state);
    MLN_TEST_OK(mln_test_map_fence(map));
    mln_view_map_snapshot after = {0};
    MLN_TEST_OK(mln_test_snapshot(map, &after, NULL));
    const uint64_t updates = after.latest_render_update_generation -
                             before.latest_render_update_generation;
    if (row->publishes) {
      TEST_ASSERT_GREATER_THAN_size_t_MESSAGE(0, updates, row->label);
    } else {
      TEST_ASSERT_EQUAL_size_t_MESSAGE(0, updates, row->label);
    }
  }

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

typedef struct frame_seek {
  const mln_test_render_fixture* fixture;
  mln_msg_demand_mode mode;
  uint32_t disposition;
  // For a rendered frame: the needs_repaint value to find.
  bool needs_repaint;
} frame_seek;

static bool frame_matches(void* context) {
  const frame_seek* seek = context;
  mln_msg_frame_demand demand = {0};
  demand.mode = seek->mode;
  MLN_TEST_OK(mln_test_demand_frame(seek->fixture->map, demand, NULL));
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(seek->fixture);
  bool matched = false;
  for (size_t index = 0; index < batch->count; index += 1) {
    const mln_msg_frame_result* result = &batch->results[index];
    matched |= result->disposition == seek->disposition &&
               (result->disposition != MLN_FRAME_DISPOSITION_RENDERED ||
                result->needs_repaint == seek->needs_repaint);
  }
  mln_test_free_frames(batch);
  return matched;
}

// Each demand waits on its own result, so the loop never decides by elapsed
// time.
static void demand_until(frame_seek seek, const char* what) {
  const mln_test_deadline deadline = mln_test_deadline_default();
  while (!frame_matches(&seek)) {
    TEST_ASSERT_FALSE_MESSAGE(mln_test_deadline_passed(deadline), what);
  }
}

static void frame_results_report_whether_the_map_needs_another_frame(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(
    mln_test_map_set_style_json(map, mln_test_red_background_style_json)
  );

  demand_until(
    (frame_seek){
      .fixture = &fixture,
      .mode = MLN_DEMAND_MODE_FORCE,
      .disposition = MLN_FRAME_DISPOSITION_RENDERED,
      .needs_repaint = false,
    },
    "the map never settled"
  );
  // Once settled, an if-needed demand finds no update. A rendered result here
  // means only that a fresh update slipped in, so demand again.
  demand_until(
    (frame_seek){
      .fixture = &fixture,
      .mode = MLN_DEMAND_MODE_IF_CHANGED,
      .disposition = MLN_FRAME_DISPOSITION_NO_UPDATE,
    },
    "an if-needed demand never found the map settled"
  );

  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("bg"),
      MLN_BUFFER_LITERAL("background-color-transition"),
      MLN_JSON_LITERAL("{\"duration\":60000}")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_style_layer_property(
    &rpc.client, map,
    (mln_msg_set_layer_property){
      MLN_BUFFER_LITERAL("bg"), MLN_BUFFER_LITERAL("background-color"),
      MLN_JSON_LITERAL("\"#0000ff\"")
    },
    rpc.mailbox, 1, NULL
  ));
  demand_until(
    (frame_seek){
      .fixture = &fixture,
      .mode = MLN_DEMAND_MODE_FORCE,
      .disposition = MLN_FRAME_DISPOSITION_RENDERED,
      .needs_repaint = true,
    },
    "a running transition never asked for another frame"
  );

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// One vector tile, which the provider holds until the case answers it.
static const char held_tile_url[] = "custom://tiles/0/0/0.pbf";
static const mln_test_provided_resource held_tile[] = {
  {.url = held_tile_url,
   .held = true,
   .has_later_response = true,
   .later_response = {.metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA}},
};

static mln_msg_frame_result render_forced(
  const mln_test_render_fixture* fixture, uint64_t token
) {
  mln_test_render_demand_forced(fixture, token);
  mln_test_frame_batch* batch = mln_test_render_wait_for_results(fixture);
  const mln_msg_frame_result result = mln_test_render_batch_result(batch, 0);
  mln_test_free_frames(batch);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_DISPOSITION_RENDERED, result.disposition);
  return result;
}

static void frame_results_report_whether_the_map_was_fully_loaded(void) {
  mln_test_provider* provider = mln_test_provider_create(held_tile, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{\"tiles\":{\"type\":\"vector\","
           "\"tiles\":[\"custom://tiles/{z}/{x}/{y}.pbf\"],\"minzoom\":0,"
           "\"maxzoom\":0}},\"layers\":[{\"id\":\"fill\",\"type\":\"fill\","
           "\"source\":\"tiles\",\"source-layer\":\"any\"}]}"
         )
  );
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  // A frame of the loaded style asks for the tile. The first update the
  // session finds can still be one from before the style loaded.
  const mln_test_deadline deadline = mln_test_deadline_default();
  while (mln_test_provider_requests(provider, held_tile_url) == 0) {
    mln_msg_frame_demand demand = {0};
    MLN_TEST_OK(mln_test_demand_frame(fixture.map, demand, NULL));
    mln_test_free_frames(mln_test_render_wait_for_results(&fixture));
    TEST_ASSERT_FALSE_MESSAGE(
      mln_test_deadline_passed(deadline), "the map never asked for its tile"
    );
  }
  const mln_msg_frame_result loading = render_forced(&fixture, 1);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_MODE_PARTIAL, loading.mode);

  const mln_test_provider_request* request =
    mln_test_provider_request_at(provider, held_tile_url, 0);
  TEST_ASSERT_NOT_NULL(request);
  const mln_test_response empty = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
  };
  mln_test_request_answer(request->handle, &empty);
  mln_test_render_until_idle(runtime, map, &fixture);
  const mln_msg_frame_result loaded = render_forced(&fixture, 2);
  TEST_ASSERT_EQUAL_UINT32(MLN_FRAME_MODE_FULL, loaded.mode);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

// One frame that removes one feature's state and sets another's shows both
// changes, on a map with nothing else to render.
static void a_frame_shows_feature_state_moved_between_features(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(mln_test_map_set_style_json(
    map,
    MLN_BUFFER_LITERAL(
      "{\"version\":8,\"transition\":{\"duration\":0},\"sources\":{\"point\":"
      "{\"type\":\"geojson\",\"data\":{\"type\":\"FeatureCollection\","
      "\"features\":[{\"type\":\"Feature\",\"id\":1,\"properties\":{},"
      "\"geometry\":{\"type\":\"Point\",\"coordinates\":[30,0]}},"
      "{\"type\":\"Feature\",\"id\":2,\"properties\":{},\"geometry\":"
      "{\"type\":\"Point\",\"coordinates\":[0,0]}}]}}},"
      "\"layers\":[{\"id\":\"point\",\"type\":\"circle\",\"source\":\"point\","
      "\"paint\":{\"circle-radius\":20,\"circle-color\":[\"case\","
      "[\"boolean\",[\"feature-state\",\"selected\"],false],\"#00ff00\",\"#"
      "ff0000\"]}}]}"
    )
  ));
  set_selected(map, "{\"selected\":true}");
  mln_test_render_until_idle(runtime, map, &fixture);
  expect_center_pixel(&fixture, red, "before the state moves");

  const mln_msg_feature_selector point_two = {
    .source_id = {.data = "point", .size = 5},
    .feature_id = {
      true, {.kind = MLN_WIRE_FEATURE_ID_U64, .data.u64_value = 2}
    },
  };
  MLN_TEST_RPC_OK(mln_rpc_remove_feature_state(
    &rpc.client, map, point_one, rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_set_feature_state(
    &rpc.client, map,
    (mln_msg_set_feature_state){
      point_two, MLN_JSON_LITERAL("{\"selected\":true}")
    },
    rpc.mailbox, 1, NULL
  ));
  render_forced(&fixture, 1);
  expect_center_pixel(&fixture, green, "the frame that moves the state");

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

// The backends whose renderer counts frames and draws per render pass:
// WebGPU, Metal, and Vulkan.
#if defined(MLN_FFI_TEST_BACKEND_METAL) || defined(MLN_FFI_TEST_BACKEND_VULKAN)
#define COUNTS_DRAWS_PER_FRAME 1
#endif

#ifdef COUNTS_DRAWS_PER_FRAME
typedef struct drawn_frame_wait {
  mln_map map;
  mln_msg_frame_stats stats;
} drawn_frame_wait;

static bool capture_drawn_frame(
  const mln_view_runtime_event* event, void* context
) {
  drawn_frame_wait* wait = context;
  if (
    event->payload.kind != MLN_EVENT_KIND_MAP_RENDER_FRAME_FINISHED ||
    event->source != wait->map ||
    event->payload.data.map_render_frame_finished_value.stats.draw_call_count ==
      0
  ) {
    return false;
  }
  wait->stats = event->payload.data.map_render_frame_finished_value.stats;
  return true;
}

static void a_drawn_frame_reports_its_statistics(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_map map = mln_test_create_map(runtime);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  MLN_TEST_OK(mln_test_map_set_style_json(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{\"point\":{\"type\":\"geojson\","
           "\"data\":{\"type\":\"Feature\",\"properties\":{},\"geometry\":"
           "{\"type\":\"Point\",\"coordinates\":[0,0]}}}},\"layers\":[{\"id\":"
           "\"circle\",\"type\":\"circle\",\"source\":\"point\",\"paint\":"
           "{\"circle-radius\":5}}]}"
         )
  ));
  mln_test_render_until_idle(runtime, map, &fixture);
  // The settled map draws its circle in this frame, whatever the frames before
  // it reported.
  mln_test_render_demand_forced(&fixture, 1);
  mln_test_free_frames(mln_test_render_wait_for_results(&fixture));

  drawn_frame_wait wait = {.map = map};
  TEST_ASSERT_TRUE(mln_test_await_event_matching(
    runtime, capture_drawn_frame, &wait, mln_test_deadline_default()
  ));
  TEST_ASSERT_GREATER_THAN_INT64(0, wait.stats.frame_count);
  TEST_ASSERT_GREATER_OR_EQUAL_INT64(
    wait.stats.draw_call_count, wait.stats.total_draw_call_count
  );

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}
#endif

MLN_TEST_GROUP {
  RUN_TEST(each_mutation_reaches_the_pixels_of_an_update_driven_host);
  RUN_TEST(a_frame_shows_a_command_group_whole_or_not_at_all);
  RUN_TEST(feature_state_stays_with_the_update_held_by_a_command_group);
  RUN_TEST(each_mutation_publishes_a_render_update_only_when_it_changes);
  RUN_TEST(frame_results_report_whether_the_map_needs_another_frame);
  RUN_TEST(frame_results_report_whether_the_map_was_fully_loaded);
  RUN_TEST(a_frame_shows_feature_state_moved_between_features);
#ifdef COUNTS_DRAWS_PER_FRAME
  RUN_TEST(a_drawn_frame_reports_its_statistics);
#endif
}
