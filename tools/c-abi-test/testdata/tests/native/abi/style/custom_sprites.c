// A plugin owns its registration until the last map using the registry is gone.
#include <maplibre_plugin_abi.h>
#include <stdatomic.h>
#include <string.h>

#include "support/style.h"
#include "support/test_support.h"

typedef struct sprite_state {
  atomic_bool drew;
  atomic_int releases;
} sprite_state;

static mln_status draw_sprite(
  void* user_data, uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, const mln_plugin_reply_writer* reply,
  mln_diagnostic* diagnostic
) {
  (void)handle;
  (void)diagnostic;
  if (opcode == MLN_PLUGIN_GUEST_OP_SPRITE_PARSE) {
    return reply->write(
      reply->context, MLN_BUFFER_LITERAL("{\"assets\":[[\"dot\",{\"parameters\":\"red\"}]]}"),
      (mln_buffer_view){0}
    );
  }
  if (opcode != MLN_PLUGIN_GUEST_OP_SPRITE_RASTERIZE) {
    return MLN_STATUS_UNSUPPORTED;
  }
  if (payload.size != 0 || request.size != 4 || memcmp(request.data + 1, "red", 3) != 0) {
    return MLN_STATUS_INVALID_ARGUMENT;
  }
  sprite_state* state = user_data;
  atomic_store(&state->drew, true);
  return reply->write(
    reply->context,
    MLN_BUFFER_LITERAL("{\"width\":1,\"height\":1,\"pixel_ratio\":1,\"sdf\":false}"),
    MLN_BUFFER_LITERAL("\xff\x00\x00\xff")
  );
}

static void release_sprite(void* user_data) {
  sprite_state* state = user_data;
  atomic_fetch_add(&state->releases, 1);
}

static mln_status register_sprite(
  const mln_plugin_host* host, void* user_data, mln_buffer_view config,
  mln_diagnostic* diagnostic
) {
  (void)config;
  const mln_plugin_registration_callbacks callbacks = {
    .size = sizeof(callbacks),
    .invoke = draw_sprite,
    .user_data = user_data,
    .release_user_data = release_sprite,
  };
  return host->call(
    host->context, MLN_PLUGIN_HOST_OP_REGISTER_SPRITE, 0, MLN_BUFFER_LITERAL("dots"),
    (mln_buffer_view){.data = (const char*)&callbacks, .size = sizeof(callbacks)},
    NULL, diagnostic
  );
}

static bool drew_sprite(void* user_data) {
  const sprite_state* state = user_data;
  return atomic_load(&state->drew);
}

static void only_an_accepted_sprite_registration_draws_and_releases(void) {
  sprite_state state = {0};
  const mln_plugin_module module = {
    .size = sizeof(module),
    .kind = MLN_PLUGIN_MODULE_KIND_ENTRY_POINT,
    .data.entry_point = {.entry = register_sprite, .user_data = &state},
  };
  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  MLN_TEST_OK(mln_registry_builder_create(true, &builder, NULL));
  MLN_TEST_OK(mln_registry_builder_enable_experimental_style(builder, NULL));
  MLN_TEST_OK(mln_registry_builder_load_plugin(builder, &module, NULL));
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_ALREADY_EXISTS, mln_registry_builder_load_plugin(builder, &module, NULL)
  );
  MLN_TEST_OK(mln_registry_builder_build(builder, &registry, NULL));
  mln_handle_dispose(builder, NULL);
  mln_runtime runtime = mln_test_create_runtime_with_options(
    (mln_runtime_options){.size = sizeof(mln_runtime_options), .registry = registry}
  );
  mln_handle_dispose(registry, NULL);

  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
      "{\"version\":8,\"sprite\":[{\"id\":\"marks\",\"org.maplibre.mlnrs:type\":\"dots\"}],"
      "\"sources\":{\"s\":{\"type\":\"geojson\",\"data\":{\"type\":\"Point\",\"coordinates\":[0,0]}}},"
      "\"layers\":[{\"id\":\"l\",\"type\":\"symbol\",\"source\":\"s\",\"layout\":{\"icon-image\":\"marks:dot\"}}]}"
    )
  );
  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  TEST_ASSERT_TRUE(mln_test_style_render_until(&fixture, drew_sprite, &state, "sprite draw"));
  TEST_ASSERT_EQUAL_INT(0, atomic_load(&state.releases));
  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&state.releases));
}

MLN_TEST_GROUP {
  RUN_TEST(only_an_accepted_sprite_registration_draws_and_releases);
}
