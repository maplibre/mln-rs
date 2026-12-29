
#include <math.h>
#include <stdatomic.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "style.h"

#include "env.h"
#include "frames.h"
#include "render.h"
#include "resources.h"
#include "status.h"
#include "unity.h"
#include "wait.h"

static bool copy_text(mln_buffer_view view, char* out, size_t capacity) {
  const bool fits = view.size < capacity;
  const size_t size = fits ? view.size : capacity - 1;
  if (size != 0) {
    memcpy(out, view.data, size);
  }
  out[size] = '\0';
  return fits;
}

static const char overflow_message[] =
  "a copied result is larger than its test buffer; raise the capacity";
typedef struct frame_wait {
  mln_map map;
  uint64_t token;
  bool found;
  uint32_t disposition;
} frame_wait;

static bool frame_arrived(void* context) {
  frame_wait* wait = context;
  mln_test_frame_batch* batch = NULL;
  if (
    mln_test_drain_frame_results(wait->map, &batch, NULL) != MLN_STATUS_OK ||
    batch == NULL
  ) {
    return wait->found;
  }
  for (size_t index = 0; index < batch->count; index += 1) {
    const mln_msg_frame_result* result = &batch->results[index];
    if (result->token == wait->token) {
      wait->found = true;
      wait->disposition = result->disposition;
    }
  }
  mln_test_free_frames(batch);
  return wait->found;
}

uint32_t mln_test_style_render_frame(const mln_test_render_fixture* fixture) {
  static atomic_uint_fast64_t next_token = 1;
  frame_wait wait = {
    .map = fixture->map,
    .token = atomic_fetch_add(&next_token, 1),
  };
  mln_msg_frame_demand demand = {0};
  demand.mode = MLN_DEMAND_MODE_FORCE;
  demand.token = wait.token;
  MLN_TEST_OK(mln_test_demand_frame(fixture->map, demand, MLN_TEST_DIAGNOSTIC));
  MLN_TEST_OK_MESSAGE(
    mln_test_render_step_until(
      fixture, frame_arrived, &wait, mln_test_deadline_default(),
      "a frame result"
    ),
    "the frame never produced a result"
  );
  return wait.disposition;
}

bool mln_test_style_render_until(
  const mln_test_render_fixture* fixture, bool (*ready)(void* context),
  void* context, const char* what
) {
  const mln_test_deadline deadline = mln_test_deadline_default();
  while (!mln_test_deadline_passed(deadline)) {
    (void)mln_test_style_render_frame(fixture);
    if (ready(context)) {
      return true;
    }
  }
  TEST_MESSAGE(what);
  return false;
}

static mln_test_feature_list read_features(
  const mln_test_render_fixture* fixture, mln_test_rpc* rpc
) {
  mln_test_feature_list list = {
    .status = mln_test_render_rpc_wait(fixture, rpc)
  };
  if (list.status == MLN_STATUS_OK) {
    const bool rendered = rpc->reply.opcode == MLN_OP_QUERY_RENDERED_FEATURES;
    mln_wire_reader reader = {rpc->reply.message.data, rpc->reply.message.size};
    mln_wire_sequence features;
    TEST_ASSERT_TRUE(
      rendered ? mln_wire_read_vec_rendered_feature(&reader, &features)
               : mln_wire_read_vec_source_feature(&reader, &features)
    );
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
    TEST_ASSERT_LESS_OR_EQUAL_size_t(MLN_TEST_FEATURE_CAPACITY, features.count);
    list.count = features.count;
    for (size_t i = 0; i < features.count; ++i) {
      mln_test_feature* copy = &list.features[i];
      mln_msg_source_feature source;
      if (rendered) {
        mln_msg_rendered_feature hit;
        TEST_ASSERT_TRUE(mln_wire_read_rendered_feature(&features.items, &hit));
        TEST_ASSERT_TRUE(
          copy_text(hit.layer_id, copy->layer_id, sizeof(copy->layer_id))
        );
        TEST_ASSERT_TRUE(
          copy_text(hit.source_id, copy->source_id, sizeof(copy->source_id))
        );
        copy->has_state = hit.state.present;
        TEST_ASSERT_TRUE(
          copy_text(hit.state.value, copy->state, sizeof(copy->state))
        );
        source =
          (mln_msg_source_feature){hit.feature_json, hit.source_layer_id};
      } else {
        TEST_ASSERT_TRUE(
          mln_wire_read_source_feature(&features.items, &source)
        );
      }
      TEST_ASSERT_TRUE(
        copy_text(source.feature_json, copy->feature, sizeof(copy->feature))
      );
      TEST_ASSERT_TRUE(copy_text(
        source.source_layer_id, copy->source_layer_id,
        sizeof(copy->source_layer_id)
      ));
    }
    TEST_ASSERT_EQUAL_size_t(0, features.items.length);
  }
  mln_test_rpc_close(rpc);
  return list;
}

mln_test_feature_list mln_test_style_query_rendered(
  const mln_test_render_fixture* fixture
) {
  const mln_msg_query_geometry geometry = {
    .kind = MLN_QUERY_GEOMETRY_BOX,
    .data.box_value = {
      .min = {.x = -4096.0, .y = -4096.0},
      .max = {.x = 4096.0, .y = 4096.0},
    }
  };
  return mln_test_style_query_rendered_with(fixture, &geometry, NULL);
}

mln_test_feature_list mln_test_style_query_rendered_with(
  const mln_test_render_fixture* fixture,
  const mln_msg_query_geometry* geometry, const mln_msg_query_options* options
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  mln_msg_rendered_query query = {.geometry = *geometry};
  if (options) query.options = *options;
  MLN_TEST_OK(mln_rpc_query_rendered_features(
    &rpc.client, fixture->map, query, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  return read_features(fixture, &rpc);
}

mln_test_feature_list mln_test_style_query_source(
  const mln_test_render_fixture* fixture, const char* source_id,
  const char* source_layer
) {
  mln_msg_query_options options = {0};
  mln_buffer_view layer = {0};
  if (source_layer != NULL) {
    layer = mln_buffer_view_from_cstr(source_layer);
    options.layer_ids = (mln_msg_option_vec_string){true, {&layer, 1}};
  }
  return mln_test_style_query_source_with(fixture, source_id, &options);
}

mln_test_feature_list mln_test_style_query_source_with(
  const mln_test_render_fixture* fixture, const char* source_id,
  const mln_msg_query_options* options
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  mln_msg_source_query query = {
    .source_id = mln_buffer_view_from_cstr(source_id)
  };
  if (options) query.options = *options;
  MLN_TEST_OK(mln_rpc_query_source_features(
    &rpc.client, fixture->map, query, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC
  ));
  return read_features(fixture, &rpc);
}

static mln_test_style_route* find_route(
  mln_test_style_route* routes, size_t route_count, mln_buffer_view url
) {
  for (size_t index = 0; index < route_count; index += 1) {
    if (
      strlen(routes[index].url) == url.size &&
      memcmp(routes[index].url, url.data, url.size) == 0
    ) {
      return &routes[index];
    }
  }
  return NULL;
}

static void serve_route(
  void* user_data, const mln_view_notice* notice, mln_buffer_view bulk
) {
  (void)bulk;
  uint64_t handle;
  const mln_msg_resource_request* request = mln_test_resource(notice, &handle);
  if (!request) return;
  const mln_test_style_server* served = user_data;
  mln_test_style_route* route =
    find_route(served->routes, served->count, request->url);
  mln_test_response response = {
    .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_FAIL,
    .metadata.outcome.data.fail_value.reason = MLN_RESOURCE_FAILURE_NOT_FOUND,
    .metadata.outcome.data.fail_value.message =
      MLN_BUFFER_LITERAL("the style suite serves no such resource"),
  };
  if (route != NULL) {
    response = (mln_test_response){
      .metadata.outcome.kind = MLN_RESOURCE_OUTCOME_DATA,
      .body.data = (const uint8_t*)route->body,
      .body.size = strlen(route->body),
    };
  }
  // Count before completing: the response can reach a query before this
  // thread runs again.
  if (route != NULL) {
    atomic_fetch_add(&route->requests, 1);
  }
  mln_test_pulse();
  mln_test_request_answer(handle, &response);
}

void mln_test_style_serve(
  mln_test_style_server* server, mln_runtime runtime,
  mln_test_style_route* routes, size_t route_count
) {
  server->routes = routes;
  server->count = route_count;
  for (size_t index = 0; index < route_count; index += 1) {
    atomic_init(&routes[index].requests, 0);
  }
  mln_test_serve(runtime, &server->host, serve_route, server);
}

mln_test_style_list mln_test_style_list_layers(mln_map map) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(
    mln_rpc_style_layers(&rpc.client, map, rpc.mailbox, 1, MLN_TEST_DIAGNOSTIC)
  );
  mln_test_rpc_wait(&rpc);
  mln_test_style_list list = {.status = rpc.reply.status};
  if (list.status == MLN_STATUS_OK) {
    mln_wire_reader reader = {rpc.reply.message.data, rpc.reply.message.size};
    mln_wire_sequence layers;
    TEST_ASSERT_TRUE(mln_wire_read_vec_style_layer(&reader, &layers));
    TEST_ASSERT_EQUAL_size_t(0, reader.length);
    TEST_ASSERT_LESS_OR_EQUAL_size_t(
      MLN_TEST_STYLE_LIST_CAPACITY, layers.count
    );
    list.count = layers.count;
    for (size_t index = 0; index < list.count; ++index) {
      mln_msg_style_layer entry;
      TEST_ASSERT_TRUE(mln_wire_read_style_layer(&layers.items, &entry));
      mln_test_style_entry* copy = &list.entries[index];
      TEST_ASSERT_TRUE(copy_text(entry.id, copy->id, sizeof(copy->id)));
      TEST_ASSERT_TRUE(
        copy_text(entry.layer_type, copy->type, sizeof(copy->type))
      );
      if (entry.source_id.present) {
        TEST_ASSERT_TRUE(copy_text(
          entry.source_id.value, copy->source_id, sizeof(copy->source_id)
        ));
      }
      if (entry.source_layer.present) {
        TEST_ASSERT_TRUE(copy_text(
          entry.source_layer.value, copy->source_layer,
          sizeof(copy->source_layer)
        ));
      }
      copy->min_zoom =
        entry.min_zoom.present ? entry.min_zoom.value : -INFINITY;
      copy->max_zoom = entry.max_zoom.present ? entry.max_zoom.value : INFINITY;
      copy->visible = entry.visible;
    }
    TEST_ASSERT_EQUAL_size_t(0, layers.items.length);
  }
  mln_test_rpc_close(&rpc);
  return list;
}

bool mln_test_style_read_source(
  mln_map map, const char* id, char* out, size_t capacity
) {
  mln_test_rpc rpc = mln_test_rpc_open();
  MLN_TEST_OK(mln_rpc_style_source_json(
    &rpc.client, map, mln_buffer_view_from_cstr(id), rpc.mailbox, 1, NULL
  ));
  bool found = false;
  MLN_TEST_OK(mln_test_rpc_text(&rpc, out, capacity, &found));
  return found;
}

bool mln_test_style_source_exists(mln_map map, const char* id) {
  char json[4096];
  return mln_test_style_read_source(map, id, json, sizeof(json));
}

mln_view_option_style_image_info mln_test_style_image(
  mln_test_rpc* rpc, mln_map map, const char* id
) {
  MLN_TEST_OK(mln_rpc_style_image(
    &rpc->client, map, mln_buffer_view_from_cstr(id), rpc->mailbox, 1,
    MLN_TEST_DIAGNOSTIC
  ));
  mln_test_rpc_wait(rpc);
  mln_test_rpc_expect(rpc, MLN_STATUS_OK, "");
  mln_wire_reader reader = {rpc->reply.message.data, rpc->reply.message.size};
  mln_view_option_style_image_info image;
  TEST_ASSERT_TRUE(mln_wire_read_option_style_image_info(&reader, &image));
  TEST_ASSERT_EQUAL_size_t(0, reader.length);
  return image;
}

bool mln_test_has_image(mln_map map, const char* id) {
  mln_test_rpc rpc = mln_test_rpc_open();
  const bool found = mln_test_style_image(&rpc, map, id).present;
  mln_test_rpc_close(&rpc);
  return found;
}
