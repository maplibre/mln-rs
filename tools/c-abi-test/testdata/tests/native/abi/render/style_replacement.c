// Style replacement under rendering.

#include "support/frames.h"
#include "support/host_graphics.h"
#include "support/map.h"
#include "support/resources.h"
#include "support/test_support.h"

typedef struct replacement_wait {
  mln_runtime runtime;
  mln_map map;
  const mln_test_render_fixture* fixture;
  uint64_t token;
  uint64_t generation;
  uint64_t render_update_generation;
  uint64_t retained_frame;
  uint64_t repainted_update;
  unsigned int observed_frame_wakes;
  bool host_requested;
  bool pending;
  bool idle;
  bool full;
} replacement_wait;

static mln_msg_render_snapshot session_snapshot(const replacement_wait* wait) {
  mln_msg_render_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_render_snapshot(wait->fixture->map, &snapshot, NULL));
  return snapshot;
}

static bool frame_finished_while_retained(void* context) {
  replacement_wait* wait = context;
  const mln_msg_render_snapshot snapshot = session_snapshot(wait);
  return snapshot.frame_generation > wait->retained_frame;
}

static uint64_t latest_update(const replacement_wait* wait) {
  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(wait->map, &snapshot, NULL));
  return snapshot.latest_render_update_generation;
}

static bool repaint_waits_for_a_demand(void* context) {
  const replacement_wait* wait = context;
  return latest_update(wait) > wait->repainted_update;
}

static void request_next(replacement_wait* wait) {
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_WAIT_FOR_UPDATE;
  demand.token = ++wait->token;
  MLN_TEST_OK(mln_test_demand_frame(wait->fixture->map, demand, NULL));
  wait->pending = true;
}

static bool note_settlement(
  const mln_view_runtime_event* event, void* context
) {
  replacement_wait* wait = context;
  if (event->generation < wait->generation) return false;
  TEST_ASSERT_NOT_EQUAL_UINT32(
    MLN_EVENT_KIND_MAP_LOADING_FAILED, event->payload.kind
  );
  if (event->payload.kind == MLN_EVENT_KIND_MAP_IDLE) wait->idle = true;
  return false;
}

static void drain_requested_frame(replacement_wait* wait) {
  mln_test_frame_batch* batch = NULL;
  const mln_status status =
    mln_test_drain_frame_results(wait->fixture->map, &batch, NULL);
  MLN_TEST_OK(status);
  if (batch != NULL) {
    TEST_ASSERT_EQUAL_size_t(1, batch->count);
    const mln_msg_frame_result result = batch->results[0];
    mln_test_free_frames(batch);
    TEST_ASSERT_EQUAL_UINT64(wait->token, result.token);
    TEST_ASSERT_EQUAL_UINT32(
      MLN_FRAME_DISPOSITION_RENDERED, result.disposition
    );
    // Runtime render events can arrive after a newer style has been applied.
    // The demanded frame identifies the update it actually rendered.
    wait->full =
      result.map_update_generation >= wait->render_update_generation &&
      result.mode == MLN_FRAME_MODE_FULL && !result.needs_repaint;
    wait->pending = false;
    mln_acquired_frame frame = MLN_HANDLE_NULL;
    MLN_TEST_OK(mln_test_acquire_frame(wait->fixture->map, &frame, NULL));
    TEST_ASSERT_NOT_EQUAL(MLN_HANDLE_NULL, frame);
    mln_test_render_release_frame(&frame);
  }
  if (!wait->pending) request_next(wait);
}

static bool replacement_settled(void* context) {
  replacement_wait* wait = context;
  const unsigned int wakes = atomic_load(&wait->fixture->frame_wakes);
  if (wakes != wait->observed_frame_wakes) {
    wait->observed_frame_wakes = wakes;
    wait->host_requested = true;
  }
  if (wait->host_requested) {
    wait->host_requested = false;
    drain_requested_frame(wait);
  }
  (void)mln_test_drain_counting_matching(wait->runtime, note_settlement, wait);
  return wait->idle && wait->full;
}

static void await_replacement(replacement_wait* wait) {
  MLN_TEST_OK(mln_test_render_step_until(
    wait->fixture, replacement_settled, wait, mln_test_deadline_default(),
    "a full frame and idle after style replacement"
  ));
}

static void waiting_demands_settle_replaced_styles_with_revalidated_tiles(
  void
) {
  static const char tile_url[] = "custom://replacement/0/0/0.pbf";
  // An empty vector tile with one layer named "any".
  static const uint8_t tile[] = {0x1a, 0x0a, 0x0a, 0x03, 'a',  'n',
                                 'y',  0x28, 0x80, 0x20, 0x78, 0x02};
  static const mln_test_provided_resource resources[] = {
    {.url = tile_url,
     .response =
       {
         .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
         .body.data = tile,
         .body.size = sizeof(tile),
         .metadata.expires_unix_ms = {true, 1},
         .metadata.etag = MLN_BUFFER_LITERAL("replacement-tile"),
         .metadata.must_revalidate = true,
       },
     .has_later_response = true,
     .later_response = {
       .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_NOT_MODIFIED,
       .metadata.expires_unix_ms = {true, 1},
       .metadata.etag = MLN_BUFFER_LITERAL("replacement-tile"),
       .metadata.must_revalidate = true,
     }},
  };
  mln_test_provider* provider = mln_test_provider_create(resources, 1);
  mln_runtime runtime = mln_test_create_runtime();
  mln_test_provider_install(runtime, provider);
  mln_msg_create_map options = mln_test_map_options();
  options.map_mode = MLN_WIRE_MAP_MODE_CONTINUOUS;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_render_prepare_map(map);
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_borrowed_ring(
    map, &fixture, 1, MLN_RENDER_DRIVER_CALLER_GRAPHICS_THREAD
  ));
  replacement_wait wait = {.runtime = runtime, .map = map, .fixture = &fixture};
  request_next(&wait);
  await_replacement(&wait);

  enum { revision_count = 2 };
  for (unsigned int revision = 0; revision < revision_count; revision += 1) {
    wait.retained_frame = session_snapshot(&wait).frame_generation;
    char style[768];
    const int size = snprintf(
      style, sizeof(style),
      "{\"version\":8,\"transition\":{\"duration\":0,\"delay\":0},"
      "\"sources\":{\"tiles-%u\":{\"type\":\"vector\","
      "\"tiles\":[\"custom://replacement/{z}/{x}/{y}.pbf\"],"
      "\"minzoom\":0,\"maxzoom\":0}},\"layers\":[{\"id\":\"fill\","
      "\"type\":\"fill\",\"source\":\"tiles-%u\",\"source-layer\":\"any\"}]}",
      revision, revision
    );
    TEST_ASSERT_GREATER_THAN_INT(0, size);
    TEST_ASSERT_LESS_THAN_INT(sizeof(style), size);
    mln_test_rpc load = mln_test_rpc_open();
    MLN_TEST_OK(mln_rpc_set_style_json(
      &load.client, map, mln_test_buffer_view(style, (size_t)size),
      load.mailbox, 1, NULL
    ));
    mln_test_rpc_wait(&load);
    MLN_TEST_OK(load.reply.status);
    wait.generation = load.reply.generation;
    wait.render_update_generation = load.reply.render_update_generation;
    mln_test_rpc_close(&load);
    wait.idle = false;
    wait.full = false;

    // A host retaining its previous presentation can service the driver and
    // consume the frame wake before it resumes draining results.
    MLN_TEST_OK(mln_test_render_step_until(
      &fixture, frame_finished_while_retained, &wait,
      mln_test_deadline_default(), "a frame during retained presentation"
    ));
    const unsigned int retained_wakes = atomic_load(&fixture.frame_wakes);
    wait.observed_frame_wakes = retained_wakes;
    (void)mln_test_drain_all(runtime);
    wait.repainted_update = latest_update(&wait);
    MLN_TEST_OK(mln_test_map_request_repaint(map));
    MLN_TEST_OK(mln_test_render_step_until(
      &fixture, repaint_waits_for_a_demand, &wait, mln_test_deadline_default(),
      "a repaint without a pending demand"
    ));
    TEST_ASSERT_EQUAL_UINT32(retained_wakes, atomic_load(&fixture.frame_wakes));

    // Resuming the host loop drains the completed demand and arms its next
    // one. A map repaint alone cannot replace this host-side wake.
    wait.host_requested = true;
    await_replacement(&wait);
  }
  TEST_ASSERT_GREATER_OR_EQUAL_INT(
    revision_count, mln_test_provider_requests(provider, tile_url)
  );
  const mln_test_provider_request* revalidated =
    mln_test_provider_request_at(provider, tile_url, 1);
  TEST_ASSERT_NOT_NULL(revalidated);
  TEST_ASSERT_EQUAL_size_t(sizeof(tile), revalidated->prior_data_size);

  (void)mln_test_drain_all(runtime);
  wait.idle = false;
  wait.full = false;
  MLN_TEST_OK(mln_test_map_request_repaint(map));
  await_replacement(&wait);
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_provider_destroy(provider);
}

static const char reload_base_style[] =
  "{\"version\":8,\"sources\":{},\"layers\":[{\"id\":\"base\","
  "\"type\":\"background\",\"paint\":{\"background-color\":\"#000000\"}}]}";

static void add_composed_circle(mln_map map) {
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("composed-point"),
      MLN_JSON_LITERAL(
        "{\"type\":\"geojson\",\"data\":{\"type\":\"Point\","
        "\"coordinates\":[0,0]}}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = MLN_JSON_LITERAL(
        "{\"id\":\"composed-circle\",\"type\":\"circle\","
        "\"source\":\"composed-point\",\"paint\":{\"circle-color\":"
        "\"#00ff00\",\"circle-radius\":20}}"
      )
    },
    rpc.mailbox, 1, NULL
  ));
}

static void expect_green_center(
  const mln_test_render_fixture* fixture, mln_map map
) {
  MLN_TEST_OK(mln_test_render_still_image(fixture, map));
  enum { side = 64 };
  uint8_t pixels[side * side * 4] = {0};
  mln_msg_pixel_layout info = {0};
  MLN_TEST_OK(
    mln_test_render_read_back(fixture, &info, pixels, sizeof(pixels))
  );
  TEST_ASSERT_EQUAL_UINT32(side, info.width);
  TEST_ASSERT_EQUAL_UINT32(side, info.height);
  // The readback is tightly packed.
  const uint8_t* center = pixels + ((side / 2 * side) + (side / 2)) * 4;
  TEST_ASSERT_EQUAL_UINT8(0, center[0]);
  TEST_ASSERT_EQUAL_UINT8(255, center[1]);
  TEST_ASSERT_EQUAL_UINT8(0, center[2]);
  TEST_ASSERT_EQUAL_UINT8(255, center[3]);
}

// A regression for the Android emulator's goldfish OpenGL driver, which once
// stopped drawing a layer that a static map added again after it reloaded its
// style.
static void a_reloaded_style_renders_a_layer_added_again(void) {
  mln_runtime runtime = mln_test_create_runtime();
  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent =
    (mln_msg_logical_extent){.width = 64, .height = 64, .scale_factor = 1.0};
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(reload_base_style));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  add_composed_circle(map);
  expect_green_center(&fixture, map);

  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"sources\":{},\"layers\":[{\"id\":"
           "\"alternate\",\"type\":\"background\",\"paint\":"
           "{\"background-color\":\"#0000ff\"}}]}"
         )
  );
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(reload_base_style));
  add_composed_circle(map);
  expect_green_center(&fixture, map);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
}

MLN_TEST_GROUP {
  RUN_TEST(waiting_demands_settle_replaced_styles_with_revalidated_tiles);
  RUN_TEST(a_reloaded_style_renders_a_layer_added_again);
}
