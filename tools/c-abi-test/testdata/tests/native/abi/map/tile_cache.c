// mln_msg_create_map.tile_cache_enabled sets whether each source keeps the
// tiles that leave the view. Each case renders a still image of one view, one
// of a view elsewhere, and one of the first view again, and counts the tile
// requests that the last image loads: a tile the source kept is only
// revalidated.
//
// Every tile is the same recorded MLT tile. A request that carries the expiry
// of an earlier response is a revalidation, which the provider answers as not
// modified and does not count. The runtime's ambient cache is off, so a tile
// the source dropped reaches the provider again as a load.

#include "support/map.h"
#include "support/resources.h"
#include "support/test_support.h"

static const char tile_cache_style_json[] =
  "{\"version\":8,\"name\":\"tile-cache\",\"sources\":{\"tiles\":{"
  "\"type\":\"vector\",\"encoding\":\"mlt\","
  "\"tiles\":[\"custom://tiles/{z}/{x}/{y}.mlt\"],"
  "\"minzoom\":0,\"maxzoom\":14}},\"layers\":[{\"id\":\"admin-lines\","
  "\"type\":\"line\",\"source\":\"tiles\",\"source-layer\":\"admin\"}]}";

typedef struct tile_server {
  uint8_t* bytes;
  size_t byte_count;
  atomic_int tile_loads;
} tile_server;

static void serve_tile(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  const mln_msg_resource_request* request = mln_test_resource(notice, &handle);
  if (!request) return;
  tile_server* server = user_data;
  const bool revalidation = request->prior_expires_unix_ms.present;
  if (request->resource_type == MLN_RESOURCE_TYPE_TILE && !revalidation) {
    atomic_fetch_add(&server->tile_loads, 1);
  }
  const mln_test_response response = {
    .metadata.outcome.kind = revalidation ? MLN_RESOURCE_OUTCOME_NOT_MODIFIED
                                          : MLN_RESOURCE_OUTCOME_DATA,
    .body.data = server->bytes,
    .body.size = revalidation ? 0 : server->byte_count,
    .metadata.expires_unix_ms = {true, 4102444800000},
  };
  mln_test_request_answer(handle, &response);
}

static void render_at(
  const mln_test_render_fixture* fixture, mln_map map, double latitude,
  double longitude
) {
  mln_msg_camera_update update = {0};
  update.camera.center.present = true;
  update.camera.zoom.present = true;
  update.camera.center.value = (mln_msg_wire_lat_lng){latitude, longitude};
  update.camera.zoom.value = 10.0;
  MLN_TEST_RPC_OK(
    mln_rpc_update_camera(&rpc.client, map, update, rpc.mailbox, 1, NULL)
  );
  MLN_TEST_OK(mln_test_render_still_image(fixture, map));
}

// Returns how many tiles the first view loads, and through `returning` how
// many it loads again after the view elsewhere. A null `tile_cache_enabled`
// leaves the option absent.
static int render_and_return(
  tile_server* server, const bool* tile_cache_enabled, int* returning
) {
  server->bytes =
    mln_test_read_fixture("map/issue12432/0-0-0.mlt", &server->byte_count);
  TEST_ASSERT_NOT_NULL_MESSAGE(
    server->bytes, "MLT fixture missing; check tests/native/fixtures"
  );
  atomic_store(&server->tile_loads, 0);

  mln_runtime runtime = mln_test_create_runtime();
  MLN_TEST_RPC_OK(mln_rpc_set_maximum_ambient_cache_size(
    &rpc.client, runtime, 0, rpc.mailbox, 1, NULL
  ));
  mln_test_host host;
  mln_test_serve(runtime, &host, serve_tile, server);

  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent =
    (mln_msg_logical_extent){.width = 256, .height = 256, .scale_factor = 1.0};
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  if (tile_cache_enabled != NULL) {
    options.tile_cache_enabled.present = true;
    options.tile_cache_enabled.value = *tile_cache_enabled;
  }
  mln_map map = mln_test_create_map_with_options(runtime, &options);
  mln_test_load_style_and_wait(map, MLN_BUFFER_LITERAL(tile_cache_style_json));
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));

  render_at(&fixture, map, 0.0, 0.0);
  const int first = atomic_load(&server->tile_loads);
  render_at(&fixture, map, 40.0, 100.0);
  const int before_return = atomic_load(&server->tile_loads);
  render_at(&fixture, map, 0.0, 0.0);
  *returning = atomic_load(&server->tile_loads) - before_return;

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&host);
  free(server->bytes);
  return first;
}

// The provider can run until the harness reclaims a runtime that a failing
// case leaves behind, so the server has static storage.
static tile_server server;

static void a_map_keeps_the_tiles_that_left_the_view_by_default(void) {
  int returning = -1;
  const int first = render_and_return(&server, NULL, &returning);
  TEST_ASSERT_GREATER_THAN_INT(0, first);
  TEST_ASSERT_EQUAL_INT(0, returning);
}

static void a_map_with_the_tile_cache_enabled_keeps_them(void) {
  const bool enabled = true;
  int returning = -1;
  const int first = render_and_return(&server, &enabled, &returning);
  TEST_ASSERT_GREATER_THAN_INT(0, first);
  TEST_ASSERT_EQUAL_INT(0, returning);
}

static void a_map_with_the_tile_cache_disabled_loads_them_again(void) {
  const bool enabled = false;
  int returning = -1;
  const int first = render_and_return(&server, &enabled, &returning);
  TEST_ASSERT_GREATER_THAN_INT(0, first);
  TEST_ASSERT_EQUAL_INT(first, returning);
}

MLN_TEST_GROUP {
  RUN_TEST(a_map_keeps_the_tiles_that_left_the_view_by_default);
  RUN_TEST(a_map_with_the_tile_cache_enabled_keeps_them);
  RUN_TEST(a_map_with_the_tile_cache_disabled_loads_them_again);
}
