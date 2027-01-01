// Custom planar CRS projections registered over the memory-isolated Plugin ABI
// (`maplibre_plugin_abi.h`): validation, user-data lifecycle, coordinate
// conversion, planar meters-per-unit scaling, and tile fetch projection
// metadata.

#include <maplibre_plugin_abi.h>
#include <math.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

#include "support/resources.h"
#include "support/style.h"
#include "support/test_support.h"
#include "support/view.h"

typedef struct projection_state {
  atomic_int forward_calls;
  atomic_int inverse_calls;
  atomic_int releases;
} projection_state;

static mln_status planar_projection_invoke(
  void* plugin_data, uint32_t opcode, uint64_t handle, mln_buffer_view request,
  mln_buffer_view payload, const mln_plugin_reply_writer* out_reply,
  mln_diagnostic* out_diagnostic
) {
  (void)handle;
  (void)request;
  (void)out_diagnostic;
  projection_state* state = plugin_data;

  if (
    opcode != MLN_PLUGIN_GUEST_OP_PROJECTION_FORWARD &&
    opcode != MLN_PLUGIN_GUEST_OP_PROJECTION_INVERSE
  ) {
    return MLN_STATUS_UNSUPPORTED;
  }

  const size_t pair_bytes = 2 * sizeof(double);
  if (payload.size % pair_bytes != 0) {
    return MLN_STATUS_INVALID_ARGUMENT;
  }
  const size_t count = payload.size / pair_bytes;
  if (opcode == MLN_PLUGIN_GUEST_OP_PROJECTION_FORWARD) {
    if (state != NULL) atomic_fetch_add(&state->forward_calls, 1);
  } else {
    if (state != NULL) atomic_fetch_add(&state->inverse_calls, 1);
  }

  double stack_out[64 * 2];
  double* out = count <= 64 ? stack_out : malloc(payload.size);
  if (out == NULL) return MLN_STATUS_NATIVE_ERROR;

  for (size_t i = 0; i < count; ++i) {
    double pair[2] = {0.0, 0.0};
    memcpy(pair, payload.data + (i * pair_bytes), pair_bytes);
    // Forward swaps (lat, lng) -> (x=lng, y=lat);
    // Inverse swaps (x, y) -> (lat=y, lng=x).
    out[(i * 2) + 0] = pair[1];
    out[(i * 2) + 1] = pair[0];
  }

  mln_status status = MLN_STATUS_OK;
  if (out_reply != NULL && out_reply->write != NULL) {
    status = out_reply->write(
      out_reply->context, (mln_buffer_view){0},
      (mln_buffer_view){.data = (const char*)out, .size = payload.size}
    );
  }
  if (out != stack_out) free(out);
  return status;
}

static void release_state(void* user_data) {
  projection_state* state = user_data;
  if (state != NULL) atomic_fetch_add(&state->releases, 1);
}

typedef struct projection_register_args {
  const char* name;
  double extent;
  mln_plugin_invoke_fn invoke;
  projection_state* state;
  mln_user_data_release release;
} projection_register_args;

static mln_status register_projection_entry(
  const mln_plugin_host* host, void* user_data, mln_buffer_view config,
  mln_diagnostic* out_diagnostic
) {
  (void)config;
  const projection_register_args* args = user_data;
  const mln_plugin_registration_callbacks callbacks = {
    .size = sizeof(mln_plugin_registration_callbacks),
    .flags = 0,
    .invoke = args->invoke,
    .user_data = args->state,
    .release_user_data = args->release,
  };
  // A planar grid with a half-meter unit, using the full matrix bounds.
  mln_rpc_client writer = {0};
  TEST_ASSERT_TRUE(
    mln_wire_write_string(&writer, mln_buffer_view_from_cstr(args->name))
  );
  TEST_ASSERT_TRUE(mln_wire_write_f64(&writer, -90.0));
  TEST_ASSERT_TRUE(mln_wire_write_f64(&writer, 90.0));
  TEST_ASSERT_TRUE(mln_wire_write_f64(&writer, args->extent));
  TEST_ASSERT_TRUE(mln_wire_write_u64(&writer, 0));  // no explicit bounds
  TEST_ASSERT_TRUE(mln_wire_write_f64(&writer, -90.0));
  TEST_ASSERT_TRUE(mln_wire_write_f64(&writer, 90.0));
  TEST_ASSERT_TRUE(mln_wire_write_f64(&writer, 0.5));
  TEST_ASSERT_TRUE(mln_wire_write_u64(&writer, 0));  // no wrapping
  TEST_ASSERT_TRUE(mln_wire_write_u64(&writer, 1));  // planar distance
  const mln_status status = host->call(
    host->context, MLN_PLUGIN_HOST_OP_REGISTER_PROJECTION, 0,
    (mln_buffer_view){writer.data, writer.length},
    (mln_buffer_view){&callbacks, sizeof(callbacks)}, NULL, out_diagnostic
  );
  free(writer.data);
  return status;
}

static mln_status load_planar_projection(
  mln_registry_builder builder, const char* name, double extent,
  mln_plugin_invoke_fn invoke, projection_state* state,
  mln_user_data_release release, mln_diagnostic* out_diagnostic
) {
  projection_register_args args = {
    .name = name,
    .extent = extent,
    .invoke = invoke,
    .state = state,
    .release = release,
  };
  const mln_plugin_entry_point_module module = {
    .entry = register_projection_entry,
    .user_data = &args,
  };
  return mln_registry_load_entry(builder, &module, out_diagnostic);
}

static void a_registered_projection_converts_and_releases_user_data(void) {
  projection_state state = {0};
  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  builder = mln_test_create_registry_builder(true);

  MLN_TEST_OK_MESSAGE(
    load_planar_projection(
      builder, "test:planar-half-m", 180.0, planar_projection_invoke, &state,
      release_state, MLN_TEST_DIAGNOSTIC
    ),
    mln_test_last_error()
  );
  registry = mln_test_build_registry(builder);
  mln_handle_dispose(builder, NULL);

  mln_runtime runtime =
    mln_test_create_runtime_with_options((mln_msg_create_runtime){
      .registry = {true, registry},
    });
  mln_handle_dispose(registry, NULL);

  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"projection\":{\"type\":\"test:planar-half-m\"},"
           "\"center\":[10,20],\"zoom\":0,\"sources\":{},\"layers\":[]}"
         )
  );

  mln_view_map_snapshot snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(map, &snapshot, MLN_TEST_DIAGNOSTIC));
  TEST_ASSERT_EQUAL_size_t(
    sizeof("test:planar-half-m") - 1, snapshot.view.projection.from.size
  );
  TEST_ASSERT_EQUAL_MEMORY(
    "test:planar-half-m", snapshot.view.projection.from.data,
    snapshot.view.projection.from.size
  );
  TEST_ASSERT_EQUAL_size_t(
    sizeof("test:planar-half-m") - 1, snapshot.view.projection.to.size
  );
  TEST_ASSERT_EQUAL_MEMORY(
    "test:planar-half-m", snapshot.view.projection.to.data,
    snapshot.view.projection.to.size
  );

  mln_msg_projected_point projected = {0};
  const mln_msg_wire_lat_lng target = {.latitude = 20.0, .longitude = 10.0};
  MLN_TEST_OK_MESSAGE(
    mln_test_project(
      map, (mln_msg_project_coordinates){.coordinates = {&target, 1}},
      &projected, MLN_TEST_DIAGNOSTIC
    ),
    mln_test_last_error()
  );
  const mln_msg_wire_screen_point pixel = projected.point;
  mln_msg_wire_lat_lng back = {0};
  MLN_TEST_OK(mln_test_unproject(
    map, (mln_msg_unproject_pixels){.points = {&pixel, 1}, .wrapped = true},
    &back, NULL
  ));
  TEST_ASSERT_DOUBLE_WITHIN(1e-4, target.latitude, back.latitude);
  TEST_ASSERT_DOUBLE_WITHIN(1e-4, target.longitude, back.longitude);

  // Planar world extent is 180 * 0.5 = 90 m across a 512 px zoom-0 tile.
  mln_msg_location_info info = {0};
  MLN_TEST_OK(mln_test_location(
    map,
    (mln_msg_location_query){
      .coordinate = {true, target}, .meters_per_pixel = true
    },
    &info, NULL
  ));
  TEST_ASSERT_DOUBLE_WITHIN(1e-3, 90.0 / 512.0, info.meters_per_pixel.value);

  // Converting with the saved view resolves the registered projection by name
  // and agrees with the live map.
  mln_msg_location_info view_info = {0};
  MLN_TEST_OK_MESSAGE(
    mln_test_location(
      map,
      (mln_msg_location_query){
        .view = mln_test_saved_view(&snapshot.view),
        .coordinate = {true, target},
        .meters_per_pixel = true
      },
      &view_info, MLN_TEST_DIAGNOSTIC
    ),
    mln_test_last_error()
  );
  TEST_ASSERT_DOUBLE_WITHIN(
    1e-6, info.meters_per_pixel.value, view_info.meters_per_pixel.value
  );

  // A map whose registry excludes built-ins draws in fallback Mercator and
  // still accepts its own snapshot view when converting.
  mln_registry_builder bare_builder = MLN_HANDLE_NULL;
  mln_registry bare_registry = MLN_HANDLE_NULL;
  bare_builder = mln_test_create_registry_builder(false);
  bare_registry = mln_test_build_registry(bare_builder);
  mln_handle_dispose(bare_builder, NULL);
  mln_runtime bare_runtime =
    mln_test_create_runtime_with_options((mln_msg_create_runtime){
      .registry = {true, bare_registry},
    });
  mln_handle_dispose(bare_registry, NULL);
  mln_map bare_map = mln_test_create_map(bare_runtime);
  mln_view_map_snapshot bare_snapshot = {0};
  MLN_TEST_OK(mln_test_snapshot(bare_map, &bare_snapshot, NULL));
  TEST_ASSERT_EQUAL_size_t(
    sizeof("mercator") - 1, bare_snapshot.view.projection.from.size
  );
  TEST_ASSERT_EQUAL_MEMORY(
    "mercator", bare_snapshot.view.projection.from.data,
    bare_snapshot.view.projection.from.size
  );
  mln_msg_projected_point bare_pixel = {0};
  MLN_TEST_OK_MESSAGE(
    mln_test_project(
      bare_map,
      (mln_msg_project_coordinates){
        .view = mln_test_saved_view(&bare_snapshot.view),
        .coordinates = {&target, 1}
      },
      &bare_pixel, MLN_TEST_DIAGNOSTIC
    ),
    mln_test_last_error()
  );
  mln_test_destroy_map(bare_map);
  mln_test_destroy_runtime(bare_runtime);

  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  TEST_ASSERT_TRUE(atomic_load(&state.forward_calls) > 0);
  TEST_ASSERT_TRUE(atomic_load(&state.inverse_calls) > 0);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&state.releases));
}

static void a_rejected_projection_registration_keeps_user_data(void) {
  projection_state state = {0};
  mln_registry_builder builder = MLN_HANDLE_NULL;
  builder = mln_test_create_registry_builder(false);

  // Bare reserved names are rejected without releasing user_data.
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_INVALID_ARGUMENT,
    load_planar_projection(
      builder, "identity", 180.0, planar_projection_invoke, &state,
      release_state, NULL
    )
  );

  // Missing invoke callback is rejected.
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_INVALID_ARGUMENT,
    load_planar_projection(
      builder, "test:missing-invoke", 180.0, NULL, &state, release_state, NULL
    )
  );

  // Non-positive extent is rejected.
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_INVALID_ARGUMENT,
    load_planar_projection(
      builder, "test:bad-extent", 0.0, planar_projection_invoke, &state,
      release_state, NULL
    )
  );
  TEST_ASSERT_EQUAL_INT(0, atomic_load(&state.releases));

  // Duplicate namespaced registration returns ALREADY_EXISTS without releasing
  // the second descriptor's user_data.
  MLN_TEST_OK(load_planar_projection(
    builder, "test:unique", 180.0, planar_projection_invoke, &state,
    release_state, NULL
  ));
  projection_state dup_state = {0};
  TEST_ASSERT_EQUAL_INT(
    MLN_STATUS_ALREADY_EXISTS,
    load_planar_projection(
      builder, "test:unique", 180.0, planar_projection_invoke, &dup_state,
      release_state, NULL
    )
  );
  TEST_ASSERT_EQUAL_INT(0, atomic_load(&dup_state.releases));

  mln_handle_dispose(builder, NULL);
  TEST_ASSERT_EQUAL_INT(1, atomic_load(&state.releases));
}

typedef struct fetch_capture {
  atomic_bool captured;
  char projection_name[64];
  mln_msg_crs_bounds tile_bounds;
} fetch_capture;

static void record_tile_fetch(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t request;
  const mln_msg_tile_fetch* info = mln_test_tile_fetch(notice, &request);
  if (!info) return;
  fetch_capture* cap = user_data;
  if (!atomic_load(&cap->captured)) {
    const size_t n =
      info->projection_name.size < sizeof(cap->projection_name) - 1
        ? info->projection_name.size
        : sizeof(cap->projection_name) - 1;
    if (n > 0 && info->projection_name.data != NULL) {
      memcpy(cap->projection_name, info->projection_name.data, n);
    }
    cap->projection_name[n] = '\0';
    cap->tile_bounds = info->tile_bounds;
    atomic_store(&cap->captured, true);
  }
  (void)mln_test_tile_data(
    request, MLN_TILE_OUTCOME_EMPTY, (mln_buffer_view){0}
  );
  mln_handle_dispose(request, NULL);
}

static bool fetch_was_captured(void* context) {
  const fetch_capture* cap = context;
  return atomic_load(&cap->captured);
}

static void a_plugin_source_receives_projection_name_and_tile_bounds(void) {
  mln_registry_builder builder = MLN_HANDLE_NULL;
  mln_registry registry = MLN_HANDLE_NULL;
  builder = mln_test_create_registry_builder(true);

  MLN_TEST_OK(load_planar_projection(
    builder, "test:fetch-grid", 180.0, planar_projection_invoke, NULL, NULL,
    NULL
  ));

  fetch_capture capture = {0};
  const mln_msg_tile_source src_opts = {
    .name = MLN_BUFFER_LITERAL("test.fetch-meta"),
    .kind.kind = MLN_TILE_SOURCE_KIND_GEOMETRY
  };
  mln_test_host tiles;
  mln_test_host_open(&tiles, record_tile_fetch, &capture);
  MLN_TEST_OK(mln_test_register_tiles(&tiles, builder, src_opts));
  registry = mln_test_build_registry(builder);
  mln_handle_dispose(builder, NULL);

  mln_runtime runtime =
    mln_test_create_runtime_with_options((mln_msg_create_runtime){
      .registry = {true, registry},
    });
  mln_handle_dispose(registry, NULL);

  mln_map map = mln_test_create_map(runtime);
  mln_test_load_style_and_wait(
    map, MLN_BUFFER_LITERAL(
           "{\"version\":8,\"projection\":{\"type\":\"test:fetch-grid\"},"
           "\"center\":[0,0],\"zoom\":0,\"sources\":{},\"layers\":[]}"
         )
  );
  MLN_TEST_RPC_OK(mln_rpc_add_style_source(
    &rpc.client, map,
    (mln_msg_add_source){
      MLN_BUFFER_LITERAL("meta"),
      MLN_JSON_LITERAL("{\"type\":\"test.fetch-meta\"}")
    },
    rpc.mailbox, 1, NULL
  ));
  MLN_TEST_RPC_OK(mln_rpc_add_style_layer(
    &rpc.client, map,
    (mln_msg_add_layer){
      .json = MLN_JSON_LITERAL(
        "{\"id\":\"meta-fill\",\"type\":\"fill\",\"source\":\"meta\"}"
      )
    },
    rpc.mailbox, 1, NULL
  ));

  mln_test_render_fixture fixture = {0};
  TEST_ASSERT_TRUE(mln_test_render_fixture_create_offscreen(map, &fixture));
  TEST_ASSERT_TRUE(mln_test_style_render_until(
    &fixture, fetch_was_captured, &capture, "tile fetch captured"
  ));
  TEST_ASSERT_EQUAL_STRING("test:fetch-grid", capture.projection_name);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, -90.0, capture.tile_bounds.min.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, -90.0, capture.tile_bounds.min.y);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 90.0, capture.tile_bounds.max.x);
  TEST_ASSERT_DOUBLE_WITHIN(1e-6, 90.0, capture.tile_bounds.max.y);

  mln_test_render_fixture_destroy(&fixture);
  mln_test_destroy_map(map);
  mln_test_destroy_runtime(runtime);
  mln_test_host_close(&tiles);
}

MLN_TEST_GROUP {
  RUN_TEST(a_registered_projection_converts_and_releases_user_data);
  RUN_TEST(a_rejected_projection_registration_keeps_user_data);
  RUN_TEST(a_plugin_source_receives_projection_name_and_tile_bounds);
}
