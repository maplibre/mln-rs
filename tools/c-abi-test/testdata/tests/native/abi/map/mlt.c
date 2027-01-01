// A map decodes MapLibre Tiles whatever integer encoding their streams use.
//
// The fixtures are a pair of tiles, one encoded with FastPFOR and one without,
// both carrying "water" and "admin" source layers. A static map's still image
// completes once the tile has loaded and rendered, after which a decoded tile
// yields its features.
//
// Every case runs for each way a tile reaches the map: a vector source's tile
// URL, which a resource provider answers, and a plugin source, which the host
// answers from its fetch callback.

#include <stdio.h>

#include "support/frames.h"
#include "support/map.h"
#include "support/resources.h"
#include "support/test_support.h"

// The source carries "encoding":"mlt" so the tiles parse as MapLibre Tiles, and
// a layer references it because a source only loads tiles once one does. The
// provider below serves every tile request, so the URL never reaches a network.
static const char mlt_style_json[] =
  "{\"version\":8,\"name\":\"mlt\",\"sources\":{\"mlt-source\":{"
  "\"type\":\"vector\",\"encoding\":\"mlt\","
  "\"tiles\":[\"custom://mlt/{z}/{x}/{y}.mlt\"],"
  "\"minzoom\":0,\"maxzoom\":0}},\"layers\":[{\"id\":\"admin-lines\","
  "\"type\":\"line\",\"source\":\"mlt-source\",\"source-layer\":\"admin\"}]}";

// The plugin source and its layer. The style they join has no sources.
static const char plugin_source_json[] = "{\"type\":\"test.mlt-source\"}";
static const char plugin_source_layer_json[] =
  "{\"id\":\"admin-lines\",\"type\":\"line\",\"source\":\"mlt-source\","
  "\"source-layer\":\"admin\"}";

typedef enum tile_delivery {
  DELIVER_FROM_URL,
  DELIVER_FROM_PLUGIN_SOURCE,
} tile_delivery;

static const tile_delivery deliveries[] = {
  DELIVER_FROM_URL,
  DELIVER_FROM_PLUGIN_SOURCE,
};

#define FOR_EACH_DELIVERY(delivery)                                        \
  for (const tile_delivery* delivery = deliveries;                         \
       delivery < deliveries + sizeof(deliveries) / sizeof(deliveries[0]); \
       delivery += 1)

static const char* delivery_name(tile_delivery delivery) {
  return delivery == DELIVER_FROM_URL ? "tile URL" : "plugin source";
}

typedef struct mlt_tile {
  uint8_t* bytes;
  size_t byte_count;
} mlt_tile;

static void serve_recorded_tile(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  const mln_msg_resource_request* request = mln_test_resource(notice, &handle);
  if (!request) return;
  const mlt_tile* tile = user_data;
  (void)request;
  const mln_test_response response = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
    .body.data = tile->bytes,
    .body.size = tile->byte_count,
  };
  mln_test_request_answer(handle, &response);
}

typedef struct mlt_map {
  mln_test_host tiles;
  mln_test_host host;
  mlt_tile tile;
  mln_runtime runtime;
  mln_map map;
  mln_test_render_fixture fixture;
} mlt_map;

// Runs on a MapLibre worker thread, where tile delivery may be called
// directly.
static void deliver_recorded_tile(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t request;
  const mln_msg_tile_fetch* info = mln_test_tile_fetch(notice, &request);
  if (!info) return;
  const mlt_tile* tile = user_data;
  (void)info;
  (void)mln_test_tile_data(
    request, MLN_TILE_OUTCOME_MLT,
    (mln_buffer_view){tile->bytes, tile->byte_count}
  );
}

static void add_plugin_source(mlt_map* map) {
  mln_test_load_style_and_wait(map->map, mln_test_empty_style_json);
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map->map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("mlt-source"), MLN_JSON_LITERAL(plugin_source_json)
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map->map,
    (mln_msg_add_layer){.json = MLN_JSON_LITERAL(plugin_source_layer_json)},
    rpc.mailbox, 1, NULL
  ));
}

static void render_recorded_tile(
  mlt_map* out, tile_delivery delivery, const char* fixture_relative_path
) {
  out->tile.bytes =
    mln_test_read_fixture(fixture_relative_path, &out->tile.byte_count);
  TEST_ASSERT_NOT_NULL_MESSAGE(
    out->tile.bytes, "MLT fixture missing; check tests/native/fixtures"
  );
  TEST_ASSERT_GREATER_THAN_size_t(0, out->tile.byte_count);

  if (delivery == DELIVER_FROM_PLUGIN_SOURCE) {
    mln_registry_builder builder = MLN_HANDLE_NULL;
    mln_registry registry = MLN_HANDLE_NULL;
    builder = mln_test_create_registry_builder(true);
    const mln_msg_tile_source source_options = {
      .name = MLN_BUFFER_LITERAL("test.mlt-source"),
      .kind.kind = MLN_TILE_SOURCE_KIND_GEOMETRY,
      .max_zoom = {true, 0}
    };
    mln_test_host_open(&out->tiles, deliver_recorded_tile, &out->tile);
    MLN_TEST_OK(mln_test_register_tiles(&out->tiles, builder, source_options));
    registry = mln_test_build_registry(builder);
    mln_handle_dispose(builder, NULL);
    out->runtime =
      mln_test_create_runtime_with_options((mln_msg_create_runtime){
        .registry = {true, registry},
      });
    mln_handle_dispose(registry, NULL);
  } else {
    out->runtime = mln_test_create_runtime();
  }
  mln_test_serve(out->runtime, &out->host, serve_recorded_tile, &out->tile);

  mln_msg_create_map options = mln_test_map_options();
  options.initial_extent =
    (mln_msg_logical_extent){.width = 64, .height = 64, .scale_factor = 1.0};
  options.map_mode = MLN_WIRE_MAP_MODE_STATIC;
  out->map = mln_test_create_map_with_options(out->runtime, &options);
  if (delivery == DELIVER_FROM_URL) {
    mln_test_load_style_and_wait(out->map, MLN_BUFFER_LITERAL(mlt_style_json));
  } else {
    add_plugin_source(out);
  }
  TEST_ASSERT_TRUE(
    mln_test_render_fixture_create_offscreen(out->map, &out->fixture)
  );
  MLN_TEST_OK(mln_test_render_still_image(&out->fixture, out->map));
}

static void destroy_mlt_map(mlt_map* map) {
  mln_test_render_fixture_destroy(&map->fixture);
  mln_test_destroy_map(map->map);
  mln_test_destroy_runtime(map->runtime);
  mln_test_host_close(&map->host);
  if (map->tiles.mailbox) mln_test_host_close(&map->tiles);
  free(map->tile.bytes);
}

static size_t count_admin_features(const mlt_map* map) {
  const mln_buffer_view source_layers[] = {MLN_BUFFER_LITERAL("admin")};
  const mln_msg_source_query input = {
    .source_id = MLN_BUFFER_LITERAL("mlt-source"),
    .options.layer_ids = {true, {source_layers, 1}},
  };
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_query_source_features(
    &rpc.client, map->fixture.map, input, rpc.mailbox, 1, NULL
  ));
  MLN_TEST_OK(mln_test_render_rpc_wait(&map->fixture, &rpc));
  mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
  mln_wire_sequence features;
  TEST_ASSERT_TRUE(mln_wire_read_vec_source_feature(&reader, &features));
  const size_t count = features.count;
  mln_test_rpc_close(&rpc);
  return count;
}

static void a_tile_decodes_with_and_without_fast_pfor(void) {
  static const char* const fixtures[] = {
    "map/issue12432/0-0-0.mlt",
    "map/issue12432/0-0-0-fastpfor.mlt",
  };
  FOR_EACH_DELIVERY(delivery) {
    for (size_t i = 0; i < sizeof(fixtures) / sizeof(fixtures[0]); i += 1) {
      mlt_map map = {0};
      render_recorded_tile(&map, *delivery, fixtures[i]);
      char message[128];
      (void)snprintf(
        message, sizeof(message), "%s, %s", delivery_name(*delivery),
        fixtures[i]
      );
      TEST_ASSERT_GREATER_THAN_size_t_MESSAGE(
        0, count_admin_features(&map), message
      );
      destroy_mlt_map(&map);
    }
  }
}

MLN_TEST_GROUP { RUN_TEST(a_tile_decodes_with_and_without_fast_pfor); }
